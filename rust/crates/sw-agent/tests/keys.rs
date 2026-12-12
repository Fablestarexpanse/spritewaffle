//! The key store, on this machine's Windows Credential Manager, under a name no person uses.
#![cfg(windows)]

use sw_agent::keys;

#[test]
fn a_key_is_kept_replaced_and_forgotten_in_credential_manager() {
    let name = format!("test provider {}", std::process::id());
    assert_eq!(keys::target(&name), format!("SpriteWaffle agent: {name}"));
    assert_eq!(keys::get(&name), None);
    assert_eq!(keys::forget(&name), Ok(()), "forgetting nothing is not an error");

    for (key, why) in [("", "paste the key first"), ("   ", "paste the key first"),
                       ("sk-1 sk-2", "that is not one key: it has a space or a line break in it, or is far too long"),
                       ("sk-1\nX: y", "that is not one key: it has a space or a line break in it, or is far too long")] {
        assert_eq!(keys::set(&name, key).unwrap_err(), why, "{key:?}");
    }
    assert_eq!(keys::get(&name), None, "a refused key is not kept");

    keys::set(&name, "  sk-or-v1-first\n").unwrap();
    assert_eq!(keys::get(&name).as_deref(), Some("sk-or-v1-first"), "kept without the paste's spaces");
    keys::set(&name, "sk-or-v1-second").unwrap();
    assert_eq!(keys::get(&name).as_deref(), Some("sk-or-v1-second"), "a new key takes the old one's place");
    keys::forget(&name).unwrap();
    assert_eq!(keys::get(&name), None);
}
