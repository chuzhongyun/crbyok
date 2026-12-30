fn main() {
    // SQLx embeds the migration directory. Track additions as well as edits.
    println!("cargo:rerun-if-changed=migrations");
}
