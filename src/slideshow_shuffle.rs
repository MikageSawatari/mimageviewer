//! Pure, deterministic slideshow order. This module never changes the reader list.

use std::collections::BTreeMap;

use crate::grid_item::GridItem;

/// Content identity plus the occurrence within the original reader order.
/// Two independent fixed hashes retain non-Unicode path bytes without allocating paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    identity: [u64; 2],
    occurrence: usize,
}

/// A proposed round travels with the existing navigation request. Only its successful
/// completion may adopt it, and only while `from_seed` still names the current session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShuffleRound {
    pub from_seed: u64,
    pub seed: u64,
    pub last: [Option<Key>; 2],
}

fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn identity(item: &GridItem) -> Option<[u64; 2]> {
    let (tag, path, entry, page) = match item {
        GridItem::Image(path) => (0u8, path, None, None),
        GridItem::ZipImage {
            zip_path,
            entry_name,
        } => (1, zip_path, Some(entry_name.as_bytes()), None),
        GridItem::PdfPage {
            pdf_path, page_num, ..
        } => (2, pdf_path, None, Some(*page_num)),
        _ => return None,
    };
    let mut hashes = [0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4];
    let mut write = |bytes: &[u8]| {
        // Length prefixes keep (path, entry) boundaries unambiguous.
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            hashes[0] = (hashes[0] ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
            hashes[1] = (hashes[1] ^ u64::from(*byte)).wrapping_mul(0x9e37_79b1_85eb_ca87);
        }
    };
    write(&[tag]);
    write(path.as_os_str().as_encoded_bytes());
    if let Some(entry) = entry {
        write(entry);
    }
    if let Some(page) = page {
        write(&page.to_le_bytes());
    }
    Some(hashes.map(mix))
}

/// Use the same original order for the viewer and prepared Collection entries.
/// Unsupported kinds are skipped; repeated source identities remain separate rows.
pub fn keyed_entries<'a>(
    entries: impl IntoIterator<Item = (usize, &'a GridItem)>,
) -> Vec<(usize, Key)> {
    let mut occurrences = BTreeMap::new();
    entries
        .into_iter()
        .filter_map(|(idx, item)| {
            let identity = identity(item)?;
            let occurrence = occurrences.entry(identity).or_insert(0usize);
            let key = Key {
                identity,
                occurrence: *occurrence,
            };
            *occurrence += 1;
            Some((idx, key))
        })
        .collect()
}

pub fn keyed_items(items: &[GridItem], base: &[usize]) -> Vec<(usize, Key)> {
    // Canonical row order keeps duplicate identity stable when a same-generation
    // filter or Details sort changes the visible subset.
    let mut keys = vec![None; items.len()];
    for (idx, key) in keyed_entries(items.iter().enumerate()) {
        keys[idx] = Some(key);
    }
    base.iter()
        .filter_map(|&idx| keys.get(idx).copied().flatten().map(|key| (idx, key)))
        .collect()
}

pub fn key_for_index(items: &[GridItem], base: &[usize], idx: usize) -> Option<Key> {
    keyed_items(items, base)
        .into_iter()
        .find_map(|(candidate, key)| (candidate == idx).then_some(key))
}

fn rank(seed: u64, key: Key) -> u64 {
    mix(seed
        ^ mix(key.identity[0])
        ^ mix(key.identity[1].rotate_left(29))
        ^ mix(key.occurrence as u64))
}

pub fn rank_keyed(
    entries: &[(usize, Key)],
    seed: u64,
    first: [Option<Key>; 2],
    last: [Option<Key>; 2],
) -> Vec<usize> {
    let mut ranked = entries.to_vec();
    ranked.sort_unstable_by_key(|&(_, key)| {
        if let Some(pos) = first.iter().position(|anchor| *anchor == Some(key)) {
            (0u8, pos as u64, key)
        } else if let Some(pos) = last.iter().position(|anchor| *anchor == Some(key)) {
            (2, pos as u64, key)
        } else {
            (1, rank(seed, key), key)
        }
    });
    ranked.into_iter().map(|(idx, _)| idx).collect()
}

pub fn ranked_order(
    items: &[GridItem],
    base: &[usize],
    seed: u64,
    first: [Option<Key>; 2],
    last: [Option<Key>; 2],
) -> Vec<usize> {
    rank_keyed(&keyed_items(items, base), seed, first, last)
}

pub fn next_round_keyed(
    entries: &[(usize, Key)],
    from_seed: u64,
    seed: u64,
    previous: [Option<Key>; 2],
    spread_size: usize,
) -> ShuffleRound {
    next_round_keyed_with_order(entries, from_seed, seed, previous, spread_size).0
}
pub fn next_round_keyed_with_order(
    entries: &[(usize, Key)],
    from_seed: u64,
    seed: u64,
    previous: [Option<Key>; 2],
    spread_size: usize,
) -> (ShuffleRound, Vec<usize>) {
    let mut ranked = entries.to_vec();
    ranked.sort_unstable_by_key(|&(_, key)| (rank(seed, key), key));
    let mut last = [None; 2];
    // At most two previous navigation pages exist. Move each offending page once;
    // for a one-spread list or odd spread overlap the repetition is unavoidable.
    for slot in 0..last.len() {
        let Some(pos) = ranked
            .iter()
            .take(spread_size.max(1))
            .position(|(_, key)| previous.contains(&Some(*key)) && !last.contains(&Some(*key)))
        else {
            break;
        };
        let entry = ranked.remove(pos);
        last[slot] = Some(entry.1);
        ranked.push(entry);
    }
    (
        ShuffleRound {
            from_seed,
            seed,
            last,
        },
        ranked.into_iter().map(|(idx, _)| idx).collect(),
    )
}

pub fn next_round(
    items: &[GridItem],
    base: &[usize],
    from_seed: u64,
    seed: u64,
    previous: [Option<Key>; 2],
    spread_size: usize,
) -> ShuffleRound {
    next_round_keyed(
        &keyed_items(items, base),
        from_seed,
        seed,
        previous,
        spread_size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn images(count: usize) -> Vec<GridItem> {
        (0..count)
            .map(|idx| GridItem::Image(format!("folder/{idx}.jpg").into()))
            .collect()
    }

    #[test]
    fn shuffle_fix1_duplicate_row_keys_survive_same_generation_filter() {
        let items = vec![
            GridItem::Image("same.jpg".into()),
            GridItem::Image("other.jpg".into()),
            GridItem::Image("same.jpg".into()),
        ];
        assert_eq!(
            key_for_index(&items, &[0, 1, 2], 2),
            key_for_index(&items, &[2, 1], 2)
        );
        assert_ne!(
            key_for_index(&items, &[0, 1, 2], 0),
            key_for_index(&items, &[0, 1, 2], 2)
        );
    }

    #[test]
    fn slideshow_shuffle_preserves_all_occurrences_and_excludes_media() {
        let image = GridItem::Image("same.jpg".into());
        let items = vec![
            image.clone(),
            GridItem::Video("v.mp4".into()),
            image,
            GridItem::Audio("a.mp3".into()),
            GridItem::ZipImage {
                zip_path: "book.zip".into(),
                entry_name: "p.jpg".into(),
            },
            GridItem::PdfPage {
                pdf_path: "book.pdf".into(),
                page_num: 3,
                content_type: None,
            },
        ];
        let base: Vec<_> = (0..items.len()).collect();
        let entries = keyed_items(&items, &base);
        assert_ne!(entries[0].1, entries[1].1);
        let mut order = rank_keyed(&entries, 42, [None; 2], [None; 2]);
        order.sort_unstable();
        assert_eq!(order, [0, 2, 4, 5]);
        assert_eq!(entries, keyed_entries(items.iter().enumerate()));
    }

    #[test]
    fn slideshow_shuffle_first_and_last_keep_their_display_order() {
        let items = images(8);
        let base: Vec<_> = (0..8).collect();
        let entries = keyed_items(&items, &base);
        let first = [Some(entries[5].1), Some(entries[2].1)];
        let last = [Some(entries[3].1), Some(entries[1].1)];
        let order = rank_keyed(&entries, 123, first, last);
        assert_eq!(&order[..2], &[5, 2]);
        assert_eq!(&order[6..], &[3, 1]);
        assert_eq!(order, rank_keyed(&entries, 123, first, last));
        // A stale anchor absent from a rebuilt list must not create a row.
        assert_eq!(rank_keyed(&entries[..4], 123, first, last).len(), 4);
    }

    #[test]
    fn slideshow_shuffle_survivor_order_is_independent_of_indices_and_additions() {
        let items = images(12);
        let base: Vec<_> = (0..items.len()).collect();
        let entries = keyed_items(&items, &base);
        let original = rank_keyed(&entries, 999, [None; 2], [None; 2]);
        let reduced: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(idx, _)| idx % 3 != 0)
            .map(|(_, item)| item.clone())
            .collect();
        let reduced_base: Vec<_> = (0..reduced.len()).collect();
        let retained: Vec<_> = original
            .iter()
            .filter(|&&idx| idx % 3 != 0)
            .map(|&idx| items[idx].clone())
            .collect();
        let rebuilt: Vec<_> = ranked_order(&reduced, &reduced_base, 999, [None; 2], [None; 2])
            .into_iter()
            .map(|idx| reduced[idx].clone())
            .collect();
        assert_eq!(retained, rebuilt);
        let mut expanded = reduced.clone();
        expanded.push(GridItem::Image("new/image.jpg".into()));
        expanded.push(GridItem::Image("new/other.jpg".into()));
        let expanded_base: Vec<_> = (0..expanded.len()).collect();
        let expanded_survivors: Vec<_> =
            ranked_order(&expanded, &expanded_base, 999, [None; 2], [None; 2])
                .into_iter()
                .filter(|idx| *idx < reduced.len())
                .map(|idx| expanded[idx].clone())
                .collect();
        assert_eq!(rebuilt, expanded_survivors);
    }

    #[test]
    fn slideshow_shuffle_three_rounds_have_complete_coverage_and_no_boundary_repeat() {
        for count in 0..=12 {
            for width in 1..=2 {
                let items = images(count);
                let base: Vec<_> = (0..count).collect();
                let entries = keyed_items(&items, &base);
                let mut seed = 1;
                let mut order = rank_keyed(&entries, seed, [None; 2], [None; 2]);
                for next_seed in [2, 3, 4] {
                    let tail_start = if count == 0 {
                        0
                    } else {
                        ((count - 1) / width) * width
                    };
                    let mut previous = [None; 2];
                    for (slot, &idx) in order[tail_start..].iter().enumerate() {
                        previous[slot] = Some(entries[idx].1);
                    }
                    let round = next_round_keyed(&entries, seed, next_seed, previous, width);
                    assert_eq!(round.from_seed, seed);
                    let next = rank_keyed(&entries, round.seed, [None; 2], round.last);
                    let mut sorted = next.clone();
                    sorted.sort_unstable();
                    assert_eq!(sorted, base);
                    if count >= width + previous.iter().flatten().count() {
                        for &idx in next.iter().take(width) {
                            assert!(!previous.contains(&Some(entries[idx].1)));
                        }
                    }
                    seed = round.seed;
                    order = next;
                }
            }
        }
    }

    #[test]
    fn slideshow_shuffle_page_and_container_identities_are_distinct() {
        let a = GridItem::PdfPage {
            pdf_path: "a.pdf".into(),
            page_num: 1,
            content_type: None,
        };
        let b = GridItem::PdfPage {
            pdf_path: "a.pdf".into(),
            page_num: 2,
            content_type: None,
        };
        let c = GridItem::ZipImage {
            zip_path: "a.pdf".into(),
            entry_name: "1".into(),
        };
        assert_ne!(identity(&a), identity(&b));
        assert_ne!(identity(&a), identity(&c));
    }
}
