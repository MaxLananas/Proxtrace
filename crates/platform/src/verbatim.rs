//! Windows hands back paths with a `\\?\` verbatim prefix, and sometimes a `\\?\UNC\` form. The folder line
//! compares paths, so this is normalised once, in a place that has tests.

/// Strip the verbatim prefix and turn the verbatim spelling of a network path back into a normal one.
pub fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{}", rest);
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    if let Some(rest) = path.strip_prefix(r"\\.\") {
        return rest.to_string();
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_are_untouched() {
        assert_eq!(strip_verbatim(r"C:\Users\owner\ws\a.txt"), r"C:\Users\owner\ws\a.txt");
    }

    #[test]
    fn the_verbatim_prefix_goes_away() {
        assert_eq!(strip_verbatim(r"\\?\C:\Users\owner\ws"), r"C:\Users\owner\ws");
    }

    #[test]
    fn verbatim_unc_becomes_a_normal_unc_path() {
        assert_eq!(strip_verbatim(r"\\?\UNC\server\share\x"), r"\\server\share\x");
    }

    #[test]
    fn a_device_prefix_goes_away() {
        assert_eq!(strip_verbatim(r"\\.\C:\x"), r"C:\x");
    }

    /// The result is fed straight into the folder line, so a path that kept its verbatim prefix would compare
    /// unequal to the root and be refused by mistake.
    #[test]
    fn both_sides_normalise_to_the_same_string() {
        let root = strip_verbatim(r"\\?\C:\Users\owner\ws");
        let file = strip_verbatim(r"\\?\C:\Users\owner\ws\a.txt");
        assert!(file.starts_with(&root));
    }
}
