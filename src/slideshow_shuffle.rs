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
    pub last: Option<Key>,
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

/// Listing paths have a separate identity domain. The existing slideshow
/// identities and occurrence numbering remain unchanged.
pub(crate) fn path_rank(seed: u64, normalized_path: &str) -> u64 {
    let mut hashes = [0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4];
    for bytes in [&[3u8][..], normalized_path.as_bytes()] {
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            hashes[0] = (hashes[0] ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
            hashes[1] = (hashes[1] ^ u64::from(*byte)).wrapping_mul(0x9e37_79b1_85eb_ca87);
        }
    }
    rank(
        seed,
        Key {
            identity: hashes.map(mix),
            occurrence: 0,
        },
    )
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
    first: Option<Key>,
    last: Option<Key>,
) -> Vec<usize> {
    let mut ranked = entries.to_vec();
    ranked.sort_unstable_by_key(|&(_, key)| {
        if first == Some(key) {
            (0u8, 0, key)
        } else if last == Some(key) {
            (2, 0, key)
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
    first: Option<Key>,
    last: Option<Key>,
) -> Vec<usize> {
    rank_keyed(&keyed_items(items, base), seed, first, last)
}
pub fn next_round_keyed_with_order(
    entries: &[(usize, Key)],
    from_seed: u64,
    seed: u64,
    previous: Option<Key>,
) -> (ShuffleRound, Vec<usize>) {
    let mut ranked = entries.to_vec();
    ranked.sort_unstable_by_key(|&(_, key)| (rank(seed, key), key));
    let last = if ranked.len() > 1
        && ranked
            .first()
            .is_some_and(|(_, key)| Some(*key) == previous)
    {
        let entry = ranked.remove(0);
        ranked.push(entry);
        previous
    } else {
        None
    };
    (
        ShuffleRound {
            from_seed,
            seed,
            last,
        },
        ranked.into_iter().map(|(idx, _)| idx).collect(),
    )
}
#[cfg(test)]
mod tests {

    #[test]
    fn listing_path_rank_is_deterministic_and_seeded() {
        assert_eq!(
            path_rank(5, "c:/books/a.jpg"),
            path_rank(5, "c:/books/a.jpg")
        );
        assert_ne!(
            path_rank(5, "c:/books/a.jpg"),
            path_rank(6, "c:/books/a.jpg")
        );
        assert_ne!(
            path_rank(5, "c:/books/a.jpg"),
            path_rank(5, "c:/other/a.jpg")
        );
        let item = GridItem::Image("c:/books/a.jpg".into());
        let key = keyed_items(&[item], &[0])[0].1;
        assert_ne!(rank(5, key), path_rank(5, "c:/books/a.jpg"));
    }

    use super::*;
    #[test]
    fn slideshow_shuffle_scalar_rounds_cover_all_rows_without_boundary_repeat() {
        for count in 0..=12 {
            let items: Vec<_> = (0..count)
                .map(|i| GridItem::Image(format!("{i}.png").into()))
                .collect();
            let base: Vec<_> = (0..count).collect();
            let keyed = keyed_items(&items, &base);
            let mut order = rank_keyed(&keyed, 1, None, None);
            let mut seed = 1;
            for new_seed in 2..=4 {
                let previous = order
                    .last()
                    .and_then(|idx| key_for_index(&items, &base, *idx));
                let (round, next) = next_round_keyed_with_order(&keyed, seed, new_seed, previous);
                assert_eq!(next, rank_keyed(&keyed, new_seed, None, round.last));
                let mut sorted = next.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, base);
                if count > 1 {
                    assert_ne!(order.last(), next.first());
                }
                order = next;
                seed = new_seed;
            }
        }
    }
    #[test]
    fn slideshow_shuffle_round_tails_can_change_across_rounds() {
        let items: Vec<_> = (0..5)
            .map(|idx| GridItem::Image(format!("{idx}.png").into()))
            .collect();
        let keyed = keyed_items(&items, &[0, 1, 2, 3, 4]);
        let mut order = rank_keyed(&keyed, 1, None, None);
        let mut tails = std::collections::BTreeSet::new();
        for seed in 2..64 {
            let previous = order
                .last()
                .and_then(|idx| key_for_index(&items, &[0, 1, 2, 3, 4], *idx));
            let (_, next) = next_round_keyed_with_order(&keyed, seed - 1, seed, previous);
            assert_ne!(order.last(), next.first());
            tails.insert(*next.last().unwrap());
            order = next;
        }
        assert!(
            tails.len() > 1,
            "a previous tail must not become a permanent tail"
        );
    }
    #[test]
    fn slideshow_shuffle_pins_duplicates_and_survivors_are_stable() {
        let items = vec![
            GridItem::Image("same.png".into()),
            GridItem::Video("v.mp4".into()),
            GridItem::Image("same.png".into()),
            GridItem::Image("other.png".into()),
        ];
        let base = [0, 1, 2, 3];
        let second = key_for_index(&items, &base, 2);
        assert_ne!(second, key_for_index(&items, &base, 0));
        assert_eq!(second, key_for_index(&items, &[2, 3], 2));
        assert_eq!(ranked_order(&items, &base, 9, second, None)[0], 2);
        let original = ranked_order(&items, &base, 9, None, None);
        let filtered = ranked_order(&items, &[2, 3], 9, None, None);
        assert_eq!(
            original
                .into_iter()
                .filter(|i| [2, 3].contains(i))
                .collect::<Vec<_>>(),
            filtered
        );
        let pages = vec![
            GridItem::Image("book.zip".into()),
            GridItem::ZipImage {
                zip_path: "book.zip".into(),
                entry_name: "a.png".into(),
            },
            GridItem::ZipImage {
                zip_path: "book.zip".into(),
                entry_name: "b.png".into(),
            },
            GridItem::PdfPage {
                pdf_path: "book.zip".into(),
                page_num: 0,
                content_type: None,
            },
            GridItem::PdfPage {
                pdf_path: "book.zip".into(),
                page_num: 1,
                content_type: None,
            },
        ];
        assert_eq!(
            keyed_items(&pages, &[0, 1, 2, 3, 4])
                .iter()
                .map(|(_, key)| *key)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            5
        );
    }
}
