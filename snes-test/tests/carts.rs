//! M0 gate: header detection identifies the mapping of every cart in tests/carts.toml.

use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    cart: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    mapping: String,
    title: String,
}

#[test]
fn cart_mappings() {
    let Some(dir) = snes_test::tests_dir() else {
        eprintln!("SNES_TESTS_DIR unset: skipping");
        return;
    };
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/carts.toml")).unwrap();
    let manifest: Manifest = toml::from_str(&text).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for e in &manifest.cart {
        let path = dir.join(&e.path);
        if !path.exists() {
            failures.push(format!("{}: missing", e.path));
            continue;
        }
        let data = snes_test::load_rom(&path).unwrap();
        match snes_core::cart::Cart::load(&data) {
            Ok(cart) => {
                let got = cart.header.mapping.name();
                if got != e.mapping || cart.header.title != e.title {
                    failures.push(format!("{}: {} {:?}, want {} {:?}", e.path, got, cart.header.title, e.mapping, e.title));
                }
            }
            Err(err) => failures.push(format!("{}: {err}", e.path)),
        }
        checked += 1;
    }
    println!("carts: {checked} checked, {} failures", failures.len());
    assert!(checked >= 20, "the M0 gate needs 20+ carts");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
