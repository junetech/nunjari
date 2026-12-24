fn main() -> std::io::Result<()> {
    // Keep Light first so Explorer uses it for the executable.
    let mut resources = winresource::WindowsResource::new();
    for (id, theme) in [("1", "light"), ("2", "dark")] {
        let path = format!("assets/icons/natjang-{theme}.ico");
        println!("cargo:rerun-if-changed={path}");
        resources.set_icon_with_id(&path, id);
    }
    resources.compile()
}
