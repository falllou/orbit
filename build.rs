//! Gives the program its icon and its manifest. See `assets/logo/README.md`.

fn main() {
    println!("cargo:rerun-if-changed=assets/logo");
    let target = |name: &str| std::env::var(format!("CARGO_CFG_TARGET_{name}")).unwrap_or_default();
    let file = match (&*target("OS"), &*target("ENV"), &*target("ARCH")) {
        ("windows", "msvc", _) => "icon.res",
        ("windows", _, "x86_64") => "icon.o",
        _ => return,
    };
    let folder = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins={folder}/assets/logo/{file}");
}
