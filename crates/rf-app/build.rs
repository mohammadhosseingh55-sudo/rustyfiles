/// "b241ace" (plus "+" when the tree had uncommitted changes) and a time, shown next to the
/// version so every copy says which code it is. The time is the commit's, so the stamp only
/// changes with a commit or a checkout; RUSTYFILES_STAMP_BUILD=1 stamps the build time instead.
///
/// Git runs with --no-optional-locks: a plain `git status` rewrites .git/index, and anything
/// watching it (as this script used to) then rebuilt rf-app on every build.
fn build_info() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("--no-optional-locks")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let hash = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let secs = if std::env::var_os("RUSTYFILES_STAMP_BUILD").is_some() {
        now()
    } else {
        git(&["log", "-1", "--format=%ct"]).and_then(|s| s.parse().ok()).unwrap_or_else(now)
    };
    println!("cargo:rustc-env=RUSTYFILES_COMMIT={hash}{}", if dirty { "+" } else { "" });
    println!("cargo:rustc-env=RUSTYFILES_BUILT={secs}");
    println!("cargo:rerun-if-env-changed=RUSTYFILES_STAMP_BUILD");
    // a new commit or a checkout rebuilds the stamp: HEAD, the branch it points at, packed refs
    // (refs live in the common dir when this is a worktree)
    if let Some(dir) = git(&["rev-parse", "--git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
    }
    // only files that exist: Cargo counts a missing one as changed on every build
    if let Some(common) = git(&["rev-parse", "--git-common-dir"]) {
        let branch = git(&["symbolic-ref", "-q", "HEAD"]);
        for f in std::iter::once("packed-refs".to_string()).chain(branch) {
            let path = format!("{common}/{f}");
            if std::path::Path::new(&path).exists() {
                println!("cargo:rerun-if-changed={path}");
            }
        }
    }
}

/// `locales/<code>.json` (UI translations, `{"<id>": "text"}`) embedded as
/// `LOCALES: &[(code, json)]`, sorted by code. Files starting with "_" are not locales.
fn locales() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut found: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let code = p.file_stem()?.to_str()?.to_string();
            (!code.starts_with('_')).then_some((code, p))
        })
        .collect();
    found.sort();
    // A `static`, not a `const`: a const is written out again where it is used, and the release build came to hold every translation
    // twice (6.8 MB more in rustyfiles.exe and in directlook.exe, seen in 0.9.8 against 0.9.4, and a start some 14 ms longer: issue 289).
    let mut out = String::from("pub static LOCALES: &[(&str, &str)] = &[\n");
    for (code, path) in &found {
        out += &format!("    ({code:?}, include_str!({:?})),\n", path.display().to_string());
    }
    out += "];\n";
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("locales.rs");
    std::fs::write(dest, out).expect("write locales.rs");
}

/// Keys allowed to use Persian while the default mode keeps the rest of the app in English.
/// These are the sources that build Settings pages and user-facing menus; adding a `t!` there
/// keeps the key in scope without changing the global locale source list.
fn partial_translation_keys() {
    const SOURCES: &[&str] = &[
        "src/settings_view.rs",
        "src/settings_rows.rs",
        "src/dock_page.rs",
        "src/desktop_page.rs",
        "src/open_rules_page.rs",
        "src/addons_page.rs",
        "src/bench_view.rs",
        "src/snip/mod.rs",
        "src/organizer/page.rs",
        "src/ctx_menu.rs",
        "src/shell/desktop/menus.rs",
        "src/dock/app_menu.rs",
        "src/select_box.rs",
        "src/text_menu.rs",
        "src/command_palette.rs",
    ];
    // Ferry also contains transfer dialogs and toasts; only its user-facing menu and Settings page are in partial scope.
    const SCOPES: &[(&str, &str, &str)] = &[
        ("src/ferry.rs", "pub(crate) fn menu_items(", "pub(crate) fn open_settings("),
        ("src/ferry.rs", "pub(crate) fn page(", "pub(crate) fn page_seen("),
    ];

    fn ws(bytes: &[u8], mut i: usize) -> usize {
        while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    }

    /// Returns the exact Rust string-literal token and the byte after it.
    fn literal(text: &str, start: usize) -> Option<(String, usize)> {
        let bytes = text.as_bytes();
        if bytes.get(start) == Some(&b'"') {
            let mut i = start + 1;
            while i < bytes.len() {
                match bytes[i] {
                    b'\\' => i += 2,
                    b'"' => return Some((text[start..=i].to_string(), i + 1)),
                    _ => i += 1,
                }
            }
            return None;
        }
        if bytes.get(start) != Some(&b'r') {
            return None;
        }
        let mut quote = start + 1;
        while bytes.get(quote) == Some(&b'#') {
            quote += 1;
        }
        if bytes.get(quote) != Some(&b'"') {
            return None;
        }
        let hashes = quote - start - 1;
        let end = format!("\"{}", "#".repeat(hashes));
        let close = text[quote + 1..].find(&end)? + quote + 1 + end.len() - 1;
        Some((text[start..=close].to_string(), close + 1))
    }

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut keys = std::collections::BTreeSet::new();
    let mut texts = Vec::new();
    for source in SOURCES {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        texts.push(std::fs::read_to_string(&path).expect("read partial translation source"));
    }
    for &(source, start_marker, end_marker) in SCOPES {
        let path = root.join(source);
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read_to_string(&path).expect("read scoped partial translation source");
        let start = text.find(start_marker).expect("partial translation scope start") + start_marker.len();
        let end = text[start..].find(end_marker).map(|offset| start + offset).expect("partial translation scope end");
        texts.push(text[start..end].to_string());
    }

    for text in texts {
        let bytes = text.as_bytes();

        let mut from = 0;
        while let Some(at) = text[from..].find("t!") {
            let pos = from + at;
            from = pos + 2;
            if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
                continue;
            }
            let mut i = ws(bytes, from);
            if bytes.get(i) != Some(&b'(') {
                continue;
            }
            i = ws(bytes, i + 1);
            if let Some((token, _)) = literal(&text, i) {
                keys.insert(token);
            }
        }

        // Inline translation pairs are keyed as `en:<English>`, just as in i18n.rs.
        let mut from = 0;
        while let Some(at) = text[from..].find("tx(") {
            let pos = from + at;
            from = pos + 3;
            if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
                continue;
            }
            let i = ws(bytes, from);
            let Some((_, after_tr)) = literal(&text, i) else { continue };
            let comma = ws(bytes, after_tr);
            if bytes.get(comma) != Some(&b',') {
                continue;
            }
            let en = ws(bytes, comma + 1);
            if let Some((token, _)) = literal(&text, en) {
                keys.insert(format!("concat!(\"en:\", {token})"));
            }
        }
    }

    let mut out = String::from("pub const PARTIAL_TRANSLATION_KEYS: &[&str] = &[\n");
    for key in keys {
        out += &format!("    {key},\n");
    }
    out += "];\n";
    let dest = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("partial_translation_keys.rs");
    std::fs::write(dest, out).expect("write partial translation keys");
}

fn main() {
    build_info();
    locales();
    partial_translation_keys();
    println!("cargo:rerun-if-changed=rustyfiles.rc");
    println!("cargo:rerun-if-changed=directlook.rc");
    println!("cargo:rerun-if-changed=assets/rustyfiles.ico");
    println!("cargo:rerun-if-changed=assets/directlook.ico");
    // each exe gets its own name (Windows shows FileDescription in Open with / Task Manager)
    // The .rc files say 0.1.0 as a placeholder: the version resource (Task Manager, Properties →
    // Details, Apps & features) gets the crate's real version, written into a copy in OUT_DIR.
    #[cfg(windows)]
    {
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
        let nums: Vec<u32> = ver.split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
        let commas = format!("{},{},{},0", nums.first().unwrap_or(&0), nums.get(1).unwrap_or(&0), nums.get(2).unwrap_or(&0));
        let out_assets = out.join("assets");
        let _ = std::fs::create_dir_all(&out_assets);
        let _ = std::fs::copy(dir.join("assets/rustyfiles.ico"), out_assets.join("rustyfiles.ico"));
        let _ = std::fs::copy(dir.join("assets/directlook.ico"), out_assets.join("directlook.ico"));
        for (rc, bin) in [("rustyfiles.rc", "rustyfiles"), ("directlook.rc", "directlook")] {
            let text = std::fs::read_to_string(dir.join(rc)).expect("read .rc")
                .replace("0,1,0,0", &commas)
                .replace("\"0.1.0\"", &format!("\"{ver}\""));
            let copy = out.join(rc);
            std::fs::write(&copy, text).expect("write .rc");
            embed_resource::compile_for(&copy, [bin], embed_resource::NONE).manifest_optional().expect("embed resources");
        }
    }
}
