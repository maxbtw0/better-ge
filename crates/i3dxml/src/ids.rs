//! Lists of ids in attributes such as `materialIds` and `skinBindNodeIds`.

/// Ids of a list. The basegame separates them with commas or with spaces. `None` = not a number: it still takes up its
/// place, because the position is the subset or bone index.
pub fn id_list(list: &str) -> impl Iterator<Item = Option<u32>> + '_ {
    parts(list).map(|t| t.parse().ok())
}

fn parts(list: &str) -> impl Iterator<Item = &str> + '_ {
    let commas = list.contains(',');
    let tokens = list.split(move |c: char| if commas { c == ',' } else { c.is_ascii_whitespace() });
    tokens.map(str::trim).filter(move |t| commas || !t.is_empty())
}

/// `list` with the ids exchanged for which `replace` has a new one. Everything else and the separator stay. `None` if
/// no id is exchanged.
pub fn replace_ids(list: &str, replace: impl Fn(u32) -> Option<u32>) -> Option<String> {
    let mut changed = false;
    let ids: Vec<_> = parts(list)
        .map(|part| match part.parse().ok().and_then(&replace) {
            Some(id) => {
                changed = true;
                id.to_string()
            }
            None => part.to_string(),
        })
        .collect();
    changed.then(|| ids.join(if list.contains(',') { "," } else { " " }))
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
        let new = |id| (id == 2).then_some(9);
        assert_eq!(replace_ids("2, 3", new).as_deref(), Some("9,3"));
        assert_eq!(replace_ids("3 2 x", new).as_deref(), Some("3 9 x"));
        assert_eq!(replace_ids("3 4", new), None);
    }
}
