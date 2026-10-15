//! Package layout rules: which paths and file extensions are allowed where.
//!
//! Paths are relative, `/`-separated, and must live either at the root (a few fixed file
//! names) or under one of the known top-level folders, each with its own list of allowed
//! extensions (lowercase).

use crate::error::Error;

/// Maximum length of an entry path, in bytes.
pub const MAX_PATH_LEN: usize = 255;
/// Maximum number of path components.
pub const MAX_DEPTH: usize = 5;

/// Files allowed at the package root (besides nothing else).
pub const ROOT_FILES: &[&str] = &[
    crate::MANIFEST_FILE,
    crate::SIGNATURE_FILE,
    "README.md",
    "LICENSE",
    "LICENSE.md",
    "LICENSE.txt",
    "NOTICE",
    "NOTICE.md",
    "CHANGELOG.md",
];

/// Top-level folders and their allowed (lowercase) file extensions.
pub const FOLDERS: &[(&str, &[&str])] = &[
    (
        "geometry",
        &["step", "stp", "glb", "gltf", "bin", "stl", "3mf", "gustave"],
    ),
    ("electrical", &["toml", "json", "ksym", "csym", "svg"]),
    ("drawings", &["dxf", "svg"]),
    ("docs", &["pdf", "md", "txt"]),
    ("thumbnails", &["webp", "png"]),
    ("family", &["wasm", "toml", "csv", "json"]),
    ("tool", &["toml", "json"]),
    ("human", &["toml", "json", "csv"]),
    ("material", &["toml", "json"]),
];

const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "lpt1", "lpt2", "lpt3",
];

/// Allowed extensions for a top-level folder, if the folder is known.
pub fn allowed_extensions(folder: &str) -> Option<&'static [&'static str]> {
    FOLDERS.iter().find(|(f, _)| *f == folder).map(|(_, e)| *e)
}

/// Validates the syntax of a relative path (no folder/extension rules).
///
/// Rejects empty paths, absolute paths, drive letters, backslashes, control characters,
/// `.`/`..`/empty/hidden components, Windows reserved names and overlong paths.
pub fn check_path_syntax(path: &str) -> Result<(), Error> {
    let bad = |reason: &str| Err(Error::unsafe_path(path, reason));
    if path.is_empty() {
        return bad("empty path");
    }
    if path.len() > MAX_PATH_LEN {
        return bad("path too long");
    }
    if path.starts_with('/') {
        return bad("absolute path");
    }
    if path.contains('\\') {
        return bad("backslash in path");
    }
    if path.contains(':') {
        return bad("drive letter or colon in path");
    }
    if path.chars().any(|c| c.is_control()) {
        return bad("control character in path");
    }
    let components: Vec<&str> = path.split('/').collect();
    if components.len() > MAX_DEPTH {
        return bad("path too deep");
    }
    for c in &components {
        if c.is_empty() {
            return bad("empty path component");
        }
        if *c == "." || *c == ".." {
            return bad("relative component `.` or `..`");
        }
        if c.starts_with('.') {
            return bad("hidden file or folder");
        }
        if c.ends_with(' ') || c.ends_with('.') {
            return bad("component ends with a space or a dot");
        }
        let stem = c.split('.').next().unwrap_or(c).to_ascii_lowercase();
        if WINDOWS_RESERVED.contains(&stem.as_str()) {
            return bad("reserved file name");
        }
    }
    Ok(())
}

/// Validates a file path against syntax, folder and extension rules.
pub fn check_file_path(path: &str) -> Result<(), Error> {
    check_path_syntax(path)?;
    let Some((folder, rest)) = path.split_once('/') else {
        if ROOT_FILES.contains(&path) {
            return Ok(());
        }
        return Err(Error::unsafe_path(path, "file not allowed at package root"));
    };
    let Some(exts) = allowed_extensions(folder) else {
        return Err(Error::unsafe_path(
            path,
            format!("unknown top-level folder `{folder}`"),
        ));
    };
    let file_name = rest.rsplit('/').next().unwrap_or(rest);
    let ext = match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => {
            return Err(Error::unsafe_path(path, "file has no extension"));
        }
    };
    if !exts.contains(&ext) {
        return Err(Error::unsafe_path(
            path,
            format!(
                "extension `.{ext}` not allowed in `{folder}/` (allowed: {})",
                exts.join(", ")
            ),
        ));
    }
    Ok(())
}

/// Validates a directory path (as found in archives as `folder/` entries).
pub fn check_dir_path(path: &str) -> Result<(), Error> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    check_path_syntax(trimmed)?;
    let folder = trimmed.split('/').next().unwrap_or(trimmed);
    if allowed_extensions(folder).is_none() {
        return Err(Error::unsafe_path(
            path,
            format!("unknown top-level folder `{folder}`"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_regular_paths() {
        for ok in [
            "cuvpkg.toml",
            "SIGNATURE",
            "geometry/model.step",
            "geometry/sizes/m6.stp",
            "electrical/terminals.toml",
            "electrical/symbol.ksym",
            "drawings/footprint.dxf",
            "docs/datasheet.pdf",
            "thumbnails/iso.webp",
            "tool/envelope.toml",
        ] {
            check_file_path(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        check_dir_path("geometry/").expect("dir");
    }

    #[test]
    fn rejects_unsafe_paths() {
        for bad in [
            "",
            "/etc/passwd",
            "../evil.step",
            "geometry/../../evil.step",
            "geometry/./model.step",
            "geometry//model.step",
            "C:/x.step",
            "geometry\\model.step",
            "geometry/.hidden.step",
            "geometry/model.exe",
            "geometry/model.STEP",
            "geometry/model",
            "geometry/.step",
            "scripts/run.sh",
            "random.txt",
            "geometry/con.step",
            "geometry/a/b/c/d/e.step",
            "geometry/model.step\n",
            "geometry/model.step ",
        ] {
            assert!(check_file_path(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(check_dir_path("scripts/").is_err());
        assert!(check_dir_path("../").is_err());
        assert!(check_file_path(&format!("docs/{}.md", "a".repeat(300))).is_err());
    }
}
