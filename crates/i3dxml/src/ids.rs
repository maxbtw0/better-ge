//! Lists of ids in attributes such as `materialIds` and `skinBindNodeIds`.

/// Ids of a list. The basegame separates them with commas or with spaces. `None` = not a number: it still takes up its
/// place, because the position is the subset or bone index.
pub fn id_list(list: &str) -> impl Iterator<Item = Option<u32>> + '_ {
    let commas = list.contains(',');
    let tokens = list.split(move |c: char| if commas { c == ',' } else { c.is_ascii_whitespace() });
    tokens.map(str::trim).filter(move |t| commas || !t.is_empty()).map(|t| t.parse().ok())
}

/// `list` with some ids exchanged, see [`id_list`]. `replace` gets the position and the id. Written like GE with commas.
pub fn map_id_list(list: &str, mut replace: impl FnMut(usize, Option<u32>) -> Option<u32>) -> String {
    fmt_id_list(id_list(list).enumerate().map(|(i, id)| replace(i, id).unwrap_or(0)))
}

/// Ids in GE's format.
pub fn fmt_id_list(ids: impl IntoIterator<Item = u32>) -> String {
    ids.into_iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_and_spaces_separate_ids() {
        let list = |s| id_list(s).collect::<Vec<_>>();
        for s in ["12,3", "12 3", "12, 3", " 12  3 "] {
            assert_eq!(list(s), [Some(12), Some(3)], "{s}");
        }
        assert_eq!(list("1,,x,4"), [Some(1), None, None, Some(4)], "invalid ids keep the position of the others");
        assert!(list("").is_empty());
        assert_eq!(map_id_list("1 2 1", |_, id| if id == Some(1) { Some(7) } else { id }), "7,2,7");
    }
}
