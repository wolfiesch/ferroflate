//! Offline messages from ferroflate.
//! - Cargo's `.cargo_vcs_info.json` format for v0.2.1 and five `bench/files.json` records
//!   (quote through windows-sys, unchanged apart from array delimiters).
//! - `cli/README.md` and the root README from “Use” onward, rendered with
//!   Pandoc 3.11 (GFM to HTML5, no wrapping or highlighting) in a minimal page.
//! - `tree.json`: https://api.github.com/repos/wolfiesch/ferroflate/git/trees/v0.2.1
//!   The 404 body and short redirect page are example responses.

pub fn cases() -> Vec<(&'static str, Vec<u8>)> {
    // Keep the same bytes on checkouts with CRLF line endings. A final LF
    // alone takes this manifest from the small parser to the level-specific one.
    let bytes = |s: &str| s.replace("\r\n", "\n").into_bytes();
    let manifest = bytes(include_str!("packages.json"));
    let without_lf = manifest.strip_suffix(b"\n").unwrap();
    assert_eq!(without_lf.len(), 1024);
    let vcs = br#"{
  "git": {
    "sha1": "f58e823d6919a69aa6d55c95da794e48fc8f8cd0"
  },
  "path_in_vcs": ""
}
"#;
    let redirect = br#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<title>Redirecting to ferroflate</title><meta http-equiv="refresh" content="0; url=/ferroflate/">
</head><body><a href="/ferroflate/">Continue to the documentation</a></body></html>"#;
    let missing = br#"{"message":"Not Found","documentation_url":"https://docs.github.com/rest/git/trees#get-a-tree","status":"404"}"#;
    vec![
        ("json-vcs", vcs.to_vec()),
        ("html-guide", bytes(include_str!("guide.html"))),
        ("api-not-found", missing.to_vec()),
        ("json-packages", without_lf.to_vec()),
        ("json-packages-lf", manifest),
        ("html-redirect", redirect.to_vec()),
        ("api-tree", bytes(include_str!("tree.json"))),
        ("html-cli", bytes(include_str!("cli.html"))),
    ]
}
