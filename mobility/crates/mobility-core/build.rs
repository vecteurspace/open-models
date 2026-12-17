//! Build identity: a digest of the engine source this library is compiled from, exposed as
//! `MOBILITY_ENGINE_BUILD` and reported in every result as `model.engine_build`. Files are
//! taken in sorted order of their path relative to this crate; each contributes its path
//! length, path and SHA-256, so two different trees never share a digest.

#[path = "src/sha256.rs"]
#[allow(dead_code)]
mod sha256;

use std::fs;
use std::path::{Path, PathBuf};

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        panic!("cannot read {}", dir.display());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let mut files = vec![root.join("Cargo.toml"), root.join("build.rs")];
    collect(&root.join("src"), &mut files);
    let mut named: Vec<(String, PathBuf)> =
        files.into_iter().map(|p| (p.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default(), p)).collect();
    named.sort();
    let mut tree = sha256::Sha256::default();
    for (name, path) in &named {
        let Ok(bytes) = fs::read(path) else {
            panic!("cannot read {}", path.display());
        };
        let mut file = sha256::Sha256::default();
        file.update(&bytes);
        tree.update(&(name.len() as u32).to_be_bytes());
        tree.update(name.as_bytes());
        tree.update(&file.finish());
    }
    let digest: String = tree.finish().iter().map(|b| format!("{b:02x}")).collect();
    println!("cargo:rustc-env=MOBILITY_ENGINE_BUILD=sha256:{digest}");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
}
