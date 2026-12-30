//! Conservative codec-configuration admission for packet-local NONREF discard.

use ffmpeg_the_third::codec::{Id, Parameters};
use ffmpeg_the_third::{Packet, codec::packet::side_data::Type as SideDataType};

/// A decoder's initial eligibility can only be revoked until it is reopened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NonrefSkip {
    Allowed,
    Disabled,
}

impl NonrefSkip {
    pub(super) fn for_decoder(params: &Parameters) -> Self {
        if supports_nonref_skip(params.id(), extradata(params)) {
            Self::Allowed
        } else {
            Self::Disabled
        }
    }

    pub(super) fn observe_timestamp(&mut self, pts: Option<i64>, best_effort: Option<i64>) {
        if pts.is_none() || pts != best_effort {
            *self = Self::Disabled;
        }
    }

    pub(super) fn observe_packet(&mut self, codec: Id, initial: &[u8], packet: &Packet) {
        if *self != Self::Allowed {
            return;
        }
        if packet
            .side_data()
            .any(|side| side.kind() == SideDataType::NewExtraData && side.data() != initial)
            || !packet
                .data()
                .is_some_and(|data| packet_matches_configuration(codec, initial, data).is_some())
        {
            *self = Self::Disabled;
        }
    }
}

pub(super) fn extradata(params: &Parameters) -> &[u8] {
    // SAFETY: codec parameters own the extradata for their entire borrowed lifetime.
    let raw = unsafe { &*params.as_ptr() };
    if raw.extradata.is_null() || raw.extradata_size <= 0 {
        return &[];
    }
    // SAFETY: the non-null FFmpeg buffer has extradata_size initialized bytes.
    unsafe { std::slice::from_raw_parts(raw.extradata, raw.extradata_size as usize) }
}

pub(super) fn supports_nonref_skip(codec: Id, data: &[u8]) -> bool {
    match codec {
        Id::H264 => avcc(data).is_some(),
        Id::HEVC => hvcc(data).is_some(),
        _ => false,
    }
}

#[cfg(test)]
pub(super) fn attach_new_extradata_for_test(packet: &mut Packet, data: &[u8]) {
    use ffmpeg_the_third::{codec::packet::Mut, ffi};
    // SAFETY: FFmpeg allocates and owns the side data on this test packet.
    unsafe {
        let dest = ffi::av_packet_new_side_data(
            packet.as_mut_ptr(),
            ffi::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA,
            data.len(),
        );
        assert!(!dest.is_null());
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest, data.len());
    }
}

fn take_byte(data: &mut &[u8]) -> Option<u8> {
    let (&byte, rest) = data.split_first()?;
    *data = rest;
    Some(byte)
}

fn take_nal<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let size = u16::from_be_bytes([take_byte(data)?, take_byte(data)?]) as usize;
    if size == 0 {
        return None;
    }
    let nal = data.get(..size)?;
    *data = data.get(size..)?;
    Some(nal)
}

fn avcc(data: &[u8]) -> Option<()> {
    let header = data.get(..6)?;
    if header[0] != 1
        || header[4] & 0xfc != 0xfc
        || header[4] & 3 == 2
        || header[5] & 0xe0 != 0xe0
        || header[5] & 31 == 0
    {
        return None;
    }
    let mut rest = &data[6..];
    for _ in 0..header[5] & 31 {
        progressive_restricted_sps(take_nal(&mut rest)?)?;
    }
    let pps_count = take_byte(&mut rest)?;
    for _ in 0..pps_count {
        if take_nal(&mut rest)?[0] & 0x9f != 8 {
            return None;
        }
    }
    if rest.is_empty() {
        return Some(());
    }
    // Optional high-profile AVCDecoderConfigurationRecord extension.
    if !high_profile(header[1])
        || take_byte(&mut rest)? & 0xfc != 0xfc
        || take_byte(&mut rest)? & 0xf8 != 0xf8
        || take_byte(&mut rest)? & 0xf8 != 0xf8
    {
        return None;
    }
    let count = take_byte(&mut rest)?;
    for _ in 0..count {
        if take_nal(&mut rest)?[0] & 0x9f != 13 {
            return None;
        }
    }
    rest.is_empty().then_some(())
}

fn hvcc(data: &[u8]) -> Option<()> {
    let header = data.get(..23)?;
    if header[0] != 1
        || header[6] & 0xc0 != 0x80
        || (header[21] >> 3) & 7 != 1
        || header[21] & 3 == 2
    {
        return None;
    }
    let mut rest = &data[23..];
    let mut has_sps = false;
    for _ in 0..header[22] {
        let kind = take_byte(&mut rest)?;
        if kind & 0x40 != 0 {
            return None;
        }
        let count = u16::from_be_bytes([take_byte(&mut rest)?, take_byte(&mut rest)?]);
        for _ in 0..count {
            let nal = take_nal(&mut rest)?;
            if hevc_nal_type(nal)? != kind & 63 {
                return None;
            }
            has_sps |= kind & 63 == 33;
        }
    }
    (rest.is_empty() && has_sps).then_some(())
}

fn hevc_nal_type(nal: &[u8]) -> Option<u8> {
    let header = nal.get(..2)?;
    // Only layer zero and the lowest temporal layer, whatever hvcC declares.
    if header[0] & 0x81 != 0 || header[1] != 1 {
        return None;
    }
    Some((header[0] >> 1) & 63)
}

/// The initial configuration has already passed admission. Inspect only NAL
/// boundaries and compare parameter sets byte-for-byte, without allocating.
fn packet_matches_configuration(codec: Id, initial: &[u8], mut data: &[u8]) -> Option<()> {
    let width = match codec {
        Id::H264 => (initial.get(4)? & 3) + 1,
        Id::HEVC => (initial.get(21)? & 3) + 1,
        _ => return None,
    };
    if data.is_empty() || width == 3 {
        return None;
    }
    while !data.is_empty() {
        let mut len = 0usize;
        for _ in 0..width {
            len = (len << 8) | usize::from(take_byte(&mut data)?);
        }
        if len == 0 {
            return None;
        }
        let nal = data.get(..len)?;
        data = data.get(len..)?;
        let matches = match codec {
            Id::H264 => {
                if nal[0] & 0x80 != 0 {
                    return None;
                }
                match nal[0] & 31 {
                    7 | 15 => avcc_contains_sps(initial, nal)?,
                    _ => true,
                }
            }
            Id::HEVC => match hevc_nal_type(nal)? {
                32 | 33 => hvcc_contains_parameter_set(initial, nal)?,
                _ => true,
            },
            _ => return None,
        };
        if !matches {
            return None;
        }
    }
    Some(())
}

fn avcc_contains_sps(initial: &[u8], nal: &[u8]) -> Option<bool> {
    // Only type 7 SPS can pass initial avcC admission. A subset SPS (15)
    // therefore cannot match any parameter set admitted at open.
    let mut rest = initial.get(6..)?;
    for _ in 0..initial[5] & 31 {
        if take_nal(&mut rest)? == nal {
            return Some(true);
        }
    }
    Some(false)
}

fn hvcc_contains_parameter_set(initial: &[u8], nal: &[u8]) -> Option<bool> {
    let mut rest = initial.get(23..)?;
    for _ in 0..initial[22] {
        take_byte(&mut rest)?;
        let count = u16::from_be_bytes([take_byte(&mut rest)?, take_byte(&mut rest)?]);
        for _ in 0..count {
            if take_nal(&mut rest)? == nal {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn high_profile(profile: u8) -> bool {
    matches!(
        profile,
        44 | 83 | 86 | 100 | 110 | 118 | 122 | 128 | 134 | 135 | 138 | 139 | 144 | 244
    )
}

fn sps_rbsp(nal: &[u8]) -> Option<Vec<u8>> {
    if *nal.first()? & 0x9f != 7 {
        return None;
    }
    let ebsp = &nal[1..];
    let mut rbsp = Vec::with_capacity(ebsp.len());
    let mut zeros = 0;
    for (i, &byte) in ebsp.iter().enumerate() {
        if zeros == 2 {
            if byte == 3 {
                if *ebsp.get(i + 1)? > 3 {
                    return None;
                }
                zeros = 0;
                continue;
            }
            if byte < 3 {
                return None;
            }
        }
        rbsp.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    Some(rbsp)
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<bool> {
        let value = self.data.get(self.pos / 8)? & (0x80 >> (self.pos % 8)) != 0;
        self.pos += 1;
        Some(value)
    }

    fn read(&mut self, count: u32) -> Option<u32> {
        let mut value = 0;
        for _ in 0..count {
            value = (value << 1) | u32::from(self.bit()?);
        }
        Some(value)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.read(zeros)?)
    }

    fn se(&mut self) -> Option<i64> {
        let code = i64::from(self.ue()?);
        Some(if code % 2 == 0 {
            -code / 2
        } else {
            (code + 1) / 2
        })
    }

    fn ue_fields(&mut self, count: usize) -> Option<()> {
        for _ in 0..count {
            self.ue()?;
        }
        Some(())
    }

    fn trailing(&mut self) -> Option<()> {
        if !self.bit()? {
            return None;
        }
        while self.pos % 8 != 0 {
            if self.bit()? {
                return None;
            }
        }
        (self.pos / 8 == self.data.len()).then_some(())
    }
}

fn progressive_restricted_sps(nal: &[u8]) -> Option<()> {
    let rbsp = sps_rbsp(nal)?;
    let mut bits = Bits {
        data: &rbsp,
        pos: 0,
    };
    let profile = bits.read(8)? as u8;
    if bits.read(8)? & 3 != 0 {
        return None;
    }
    bits.read(8)?; // level_idc
    if bits.ue()? > 31 {
        return None;
    }
    if high_profile(profile) {
        let chroma = bits.ue()?;
        if chroma > 3 {
            return None;
        }
        if chroma == 3 {
            bits.bit()?;
        }
        if bits.ue()? > 6 || bits.ue()? > 6 {
            return None;
        }
        bits.bit()?;
        if bits.bit()? {
            for index in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.bit()? {
                    scaling_list(&mut bits, if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    } else if !matches!(profile, 66 | 77 | 88) {
        return None;
    }
    if bits.ue()? > 12 {
        return None;
    }
    match bits.ue()? {
        0 => {
            if bits.ue()? > 12 {
                return None;
            }
        }
        1 => {
            bits.bit()?;
            bits.se()?;
            bits.se()?;
            let count = bits.ue()?;
            if count > 255 {
                return None;
            }
            for _ in 0..count {
                bits.se()?;
            }
        }
        2 => {}
        _ => return None,
    }
    bits.ue()?; // max_num_ref_frames
    bits.bit()?;
    bits.ue_fields(2)?;
    if !bits.bit()? {
        // frame_mbs_only_flag
        return None;
    }
    bits.bit()?;
    if bits.bit()? {
        bits.ue_fields(4)?;
    }
    if !bits.bit()? {
        // vui_parameters_present_flag
        return None;
    }
    restricted_vui(&mut bits)?;
    bits.trailing()
}

fn scaling_list(bits: &mut Bits<'_>, size: usize) -> Option<()> {
    let mut last = 8;
    let mut next = 8;
    for _ in 0..size {
        if next != 0 {
            next = (last + bits.se()?).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn restricted_vui(bits: &mut Bits<'_>) -> Option<()> {
    if bits.bit()? && bits.read(8)? == 255 {
        bits.read(32)?;
    }
    if bits.bit()? {
        bits.bit()?;
    }
    if bits.bit()? {
        bits.read(4)?;
        if bits.bit()? {
            bits.read(24)?;
        }
    }
    if bits.bit()? {
        bits.ue_fields(2)?;
    }
    if bits.bit()? {
        bits.read(32)?;
        bits.read(32)?;
        bits.bit()?;
    }
    let nal_hrd = bits.bit()?;
    if nal_hrd {
        hrd(bits)?;
    }
    let vcl_hrd = bits.bit()?;
    if vcl_hrd {
        hrd(bits)?;
    }
    if nal_hrd || vcl_hrd {
        bits.bit()?;
    }
    bits.bit()?; // pic_struct_present_flag
    if !bits.bit()? {
        // bitstream_restriction_flag
        return None;
    }
    bits.bit()?;
    bits.ue_fields(6)
}

fn hrd(bits: &mut Bits<'_>) -> Option<()> {
    let count = bits.ue()?;
    if count > 31 {
        return None;
    }
    bits.read(8)?;
    for _ in 0..=count {
        bits.ue_fields(2)?;
        bits.bit()?;
    }
    bits.read(20)?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sps(frame_only: bool, restricted: bool) -> Vec<u8> {
        let mut nal = vec![0x67, 66, 0, 30];
        // Baseline SPS through pic_height_in_map_units_minus1.
        let mut syntax = String::from("1111010011");
        syntax.push(if frame_only { '1' } else { '0' });
        if !frame_only {
            syntax.push('0'); // mb_adaptive_frame_field_flag
        }
        syntax.push_str("101"); // direct_8x8, no crop, VUI present
        syntax.push_str("00000000"); // no optional VUI fields through pic_struct
        syntax.push(if restricted { '1' } else { '0' });
        if restricted {
            syntax.push_str("111111010"); // mv flag, five ue(0), ue(1)
        }
        syntax.push('1'); // rbsp_stop_one_bit
        while syntax.len() % 8 != 0 {
            syntax.push('0');
        }
        for byte in syntax.as_bytes().chunks_exact(8) {
            nal.push(
                byte.iter()
                    .fold(0, |value, bit| (value << 1) | (bit - b'0')),
            );
        }
        nal
    }

    fn config(sps_list: &[Vec<u8>]) -> Vec<u8> {
        let mut data = vec![1, 66, 0, 30, 0xff, 0xe0 | sps_list.len() as u8];
        for nal in sps_list {
            data.extend((nal.len() as u16).to_be_bytes());
            data.extend(nal);
        }
        data.extend([1, 0, 2, 0x68, 0x80]);
        data
    }

    #[test]
    fn nonref_every_avcc_sps_must_be_progressive_and_restricted() {
        let good = sps(true, true);
        assert!(supports_nonref_skip(Id::H264, &config(&[good.clone()])));
        assert!(supports_nonref_skip(
            Id::H264,
            &config(&[good.clone(), good.clone()])
        ));
        for bad in [sps(false, true), sps(true, false)] {
            assert!(!supports_nonref_skip(Id::H264, &config(&[bad.clone()])));
            assert!(!supports_nonref_skip(
                Id::H264,
                &config(&[good.clone(), bad])
            ));
        }
        let data = config(&[good]);
        for length in 0..data.len() {
            assert!(!supports_nonref_skip(Id::H264, &data[..length]));
        }
    }

    #[test]
    fn nonref_timestamp_mismatch_is_permanent_for_decoder() {
        for (pts, best) in [(None, Some(1)), (Some(1), Some(2)), (Some(1), None)] {
            let mut state = NonrefSkip::Allowed;
            state.observe_timestamp(Some(0), Some(0));
            assert_eq!(state, NonrefSkip::Allowed);
            state.observe_timestamp(pts, best);
            state.observe_timestamp(Some(3), Some(3));
            assert_eq!(state, NonrefSkip::Disabled);
        }
    }

    fn length_prefixed(nal: &[u8], width: usize) -> Vec<u8> {
        let mut data = (nal.len() as u32).to_be_bytes()[4 - width..].to_vec();
        data.extend(nal);
        data
    }

    fn hvcc_config(nals: &[&[u8]]) -> Vec<u8> {
        let mut data = vec![0; 23];
        data[0] = 1;
        data[6] = 0x80;
        data[21] = (1 << 3) | 3;
        data[22] = nals.len() as u8;
        for nal in nals {
            data.extend([(nal[0] >> 1) & 63, 0, 1]);
            data.extend((nal.len() as u16).to_be_bytes());
            data.extend(*nal);
        }
        data
    }

    #[test]
    fn nonref_packet_parameter_sets_must_match_initial_configuration() {
        let good = sps(true, true);
        let changed = sps(true, false);
        for width in [1, 2, 4] {
            let mut initial = config(&[good.clone()]);
            initial[4] = 0xfc | (width as u8 - 1);
            assert!(supports_nonref_skip(Id::H264, &initial));
            let same = Packet::copy(&length_prefixed(&good, width));
            let mut state = NonrefSkip::Allowed;
            state.observe_packet(Id::H264, &initial, &same);
            assert_eq!(state, NonrefSkip::Allowed);
            state.observe_packet(
                Id::H264,
                &initial,
                &Packet::copy(&length_prefixed(&changed, width)),
            );
            assert_eq!(state, NonrefSkip::Disabled);
            state.observe_packet(Id::H264, &initial, &same);
            assert_eq!(state, NonrefSkip::Disabled);

            let mut subset = good.clone();
            subset[0] = 0x6f;
            let mut state = NonrefSkip::Allowed;
            state.observe_packet(
                Id::H264,
                &initial,
                &Packet::copy(&length_prefixed(&subset, width)),
            );
            assert_eq!(state, NonrefSkip::Disabled);
            let mut broken = length_prefixed(&good, width);
            broken.pop();
            let mut state = NonrefSkip::Allowed;
            state.observe_packet(Id::H264, &initial, &Packet::copy(&broken));
            assert_eq!(state, NonrefSkip::Disabled);
        }

        let vps = [0x40, 1, 0x80];
        let sps = [0x42, 1, 0x80];
        let initial = hvcc_config(&[&vps, &sps]);
        for nal in [&vps, &sps] {
            let mut state = NonrefSkip::Allowed;
            state.observe_packet(Id::HEVC, &initial, &Packet::copy(&length_prefixed(nal, 4)));
            assert_eq!(state, NonrefSkip::Allowed);
            let mut changed = *nal;
            changed[2] ^= 1;
            state.observe_packet(
                Id::HEVC,
                &initial,
                &Packet::copy(&length_prefixed(&changed, 4)),
            );
            assert_eq!(state, NonrefSkip::Disabled);
        }
        // A picture above the declared single temporal layer.
        let mut state = NonrefSkip::Allowed;
        for (temporal_id_plus1, expected) in [(1, NonrefSkip::Allowed), (2, NonrefSkip::Disabled)] {
            let picture = length_prefixed(&[0x02, temporal_id_plus1, 0x80], 4);
            state.observe_packet(Id::HEVC, &initial, &Packet::copy(&picture));
            assert_eq!(state, expected);
        }
    }

    #[test]
    fn nonref_packet_new_extradata_requires_byte_identity() {
        let initial = config(&[sps(true, true)]);
        let nal = length_prefixed(&[0x65, 0x80], 4);
        let mut same = Packet::copy(&nal);
        attach_new_extradata_for_test(&mut same, &initial);
        let mut state = NonrefSkip::Allowed;
        state.observe_packet(Id::H264, &initial, &same);
        assert_eq!(state, NonrefSkip::Allowed);
        let mut changed = Packet::copy(&nal);
        attach_new_extradata_for_test(&mut changed, &config(&[sps(true, false)]));
        state.observe_packet(Id::H264, &initial, &changed);
        assert_eq!(state, NonrefSkip::Disabled);
    }

    #[test]
    fn nonref_hvcc_requires_sps_layer_zero_and_supported_length_width() {
        let vps = [0x40, 1, 0x80];
        let sps = [0x42, 1, 0x80];
        let valid = hvcc_config(&[&vps, &sps]);
        assert!(supports_nonref_skip(Id::HEVC, &valid));
        assert!(!supports_nonref_skip(Id::HEVC, &hvcc_config(&[&vps])));
        let layered = [0x42, 9, 0x80];
        assert!(!supports_nonref_skip(
            Id::HEVC,
            &hvcc_config(&[&vps, &layered])
        ));
        // Only a stream that declares itself progressive and not interlaced.
        for source_flags in [0x00, 0x40, 0xc0] {
            let mut interlaced = valid.clone();
            interlaced[6] = source_flags;
            assert!(!supports_nonref_skip(Id::HEVC, &interlaced));
        }
        let mut invalid = valid;
        invalid[21] = (invalid[21] & !3) | 2;
        assert!(!supports_nonref_skip(Id::HEVC, &invalid));
    }
}
