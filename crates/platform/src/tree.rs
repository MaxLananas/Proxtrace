//! Which processes belong to us, so a child tree can be checked and cleaned up.

use std::collections::BTreeSet;

/// Every pid in the tree, given each process and its parent. A cycle terminates, because a hostile parent id
/// must not cost the app its ability to answer.
pub fn descendants(roots: &[u32], parent_of: &[(u32, u32)]) -> BTreeSet<u32> {
    let mut found: BTreeSet<u32> = roots.iter().copied().collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (pid, parent) in parent_of {
            if found.contains(parent) && found.insert(*pid) {
                changed = true;
            }
        }
    }
    found
}

/// Visible windows that belong to a process we started. The window test asserts this is empty.
pub fn intruders(tree: &BTreeSet<u32>, windows: &[(u32, String)]) -> Vec<(u32, String)> {
    windows.iter().filter(|(pid, _)| tree.contains(pid)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grandchildren_are_found() {
        let tree = descendants(&[1], &[(2, 1), (3, 2), (4, 3), (99, 50)]);
        assert_eq!(tree.iter().copied().collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn an_unrelated_process_is_not_ours() {
        let tree = descendants(&[1], &[(2, 1), (99, 50)]);
        assert!(!tree.contains(&99));
    }

    #[test]
    fn a_visible_window_owned_by_a_child_is_an_intruder() {
        let tree = descendants(&[1], &[(2, 1)]);
        let windows = vec![(2u32, "ConsoleWindowClass".to_string()), (77u32, "Notepad".to_string())];
        let bad = intruders(&tree, &windows);
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].0, 2);
    }

    #[test]
    fn a_cycle_terminates() {
        let tree = descendants(&[1], &[(2, 1), (1, 2)]);
        assert!(tree.contains(&1) && tree.contains(&2));
    }
}
