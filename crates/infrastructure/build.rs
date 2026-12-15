// The migrations are embedded at compile time (persistence::migrations): rebuild when one is added or renamed.
fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=database/schema");
}
