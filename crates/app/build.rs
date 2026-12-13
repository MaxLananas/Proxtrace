//! The Windows resource: the icon, and the four strings Explorer's properties dialog shows.
//!
//! This is the only part of the build that runs before compilation and only on Windows, because that is where the
//! resource compiler lives. On every other target it is a no-op with a `rerun-if-changed`, so a Linux build — which is
//! where the tests run — does not care that it exists.
//!
//! The icon is a real multi-resolution `.ico` (16, 20, 24, 32, 48, 64, 128 and 256 px), not a single bitmap Windows
//! scales badly. `assets/build_icon.py` regenerates it from the mark.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/proxtrace.ico");

    #[cfg(windows)]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/proxtrace.ico"));
        // What the file says about itself when somebody right-clicks it. A binary that says nothing looks like something
        // that was dropped on the machine rather than installed on it, and this program asks to be trusted with a folder.
        resource.set("ProductName", "Proxtrace");
        resource.set("FileDescription", "Proxtrace - lends one folder to one agent, and records what it does");
        resource.set("OriginalFilename", "proxtrace.exe");
        resource.set("LegalCopyright", "MIT OR Apache-2.0");
        resource
            .compile()
            .expect("the Windows resource (icon and version strings) should compile; assets/proxtrace.ico is committed");
    }
}
