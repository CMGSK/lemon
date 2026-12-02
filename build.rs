fn main() {
    // `sqlx::migrate!` embeds the migrations at compile time, so a new file
    // in this directory has to trigger a rebuild.
    println!("cargo:rerun-if-changed=migrations");
}
