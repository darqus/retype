//! Track build-time embedding of the update public key.

fn main() {
    println!("cargo:rerun-if-env-changed=RETYPE_UPDATE_KEY");
}
