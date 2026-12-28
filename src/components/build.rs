#[path = "../../config/generate.rs"]
mod generate;

fn main() {
    generate::numeric_defaults("../../config/defaults.json");
}
