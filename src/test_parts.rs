//! Splits one long table test into several tests without dropping a row.
//! The part count is the list length, so a missing part cannot be left out silently.

macro_rules! in_parts {
    ($name:ident => $body:ident [$($part:ident)+]) => {
        mod $name {
            #[allow(non_camel_case_types)]
            enum Part {
                $($part,)+
                Count,
            }
            $(
                #[test]
                fn $part() {
                    super::$body(Part::$part as usize, Part::Count as usize);
                }
            )+
        }
    };
}
pub(crate) use in_parts;

/// Every row goes to exactly one part.
pub(crate) fn rows_of<T>(
    rows: impl IntoIterator<Item = T>,
    part: usize,
    parts: usize,
) -> impl Iterator<Item = T> {
    rows.into_iter()
        .enumerate()
        .filter(move |(row, _)| row % parts == part)
        .map(|(_, row)| row)
}

#[test]
fn parts_cover_every_row_once() {
    let mut rows: Vec<usize> = (0..4).flat_map(|part| rows_of(0..11, part, 4)).collect();
    rows.sort_unstable();
    assert_eq!(rows, (0..11).collect::<Vec<_>>());
}
