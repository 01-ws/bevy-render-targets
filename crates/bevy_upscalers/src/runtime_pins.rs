//! The FSR 4 and XeSS runtimes that `auto-install` provisions: where they come
//! from, what they must hash to, and where they are cached.
//!
//! One list for both sides: build.rs downloads and verifies the files, and the
//! game (runtime_dll.rs) finds the cached copy and checks it again before
//! loading it. The pins are the ones in scripts/fetch_vendor_sdks.ps1.

/// A vendor runtime taken out of a pinned archive.
pub struct Runtime {
    /// What it is for, in messages.
    pub what: &'static str,
    /// The cargo feature that uses it.
    pub feature: &'static str,
    /// The archive.
    pub url: &'static str,
    /// The archive's file name, also the name of one put in the cache by hand.
    pub archive: &'static str,
    /// The archive's SHA-256, where it has a fixed one. GitHub builds tag
    /// archives on request, so those have none: the files taken out are checked.
    pub archive_sha256: Option<&'static str>,
    /// Folder under the target directory, next to DLSS's `dlss-sdk`.
    pub folder: &'static str,
    /// Path in the archive (below the archive's top folder, if it has one) and
    /// SHA-256 of each file taken. They are cached under their file name.
    pub files: &'static [(&'static str, &'static str)],
}

/// Folder under the target directory that holds every provisioned runtime.
pub const CACHE: &str = "vendor-runtimes";

/// AMD FSR SDK 2.4.0: the signed FSR upscaler and its loader.
pub const FSR4: Runtime = Runtime {
    what: "AMD FSR SDK 2.4.0",
    feature: "fsr4",
    // The tag's source archive: AMD attaches no file to the release.
    url: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/archive/refs/tags/v2.4.0.zip",
    archive: "FidelityFX-SDK-v2.4.0.zip",
    archive_sha256: None,
    folder: "FidelityFX-SDK-2.4.0",
    files: &[
        (
            "Kits/FidelityFX/signedbin/amd_fidelityfx_upscaler_dx12.dll",
            "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
        ),
        (
            "Kits/FidelityFX/signedbin/amd_fidelityfx_loader_dx12.dll",
            "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
        ),
    ],
};

/// Intel XeSS SDK 3.0.2: the signed XeSS super resolution runtime.
pub const XESS: Runtime = Runtime {
    what: "Intel XeSS SDK 3.0.2",
    feature: "xess",
    url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
    archive: "XeSS_SDK_3.0.2.zip",
    archive_sha256: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
    folder: "XeSS_SDK_3.0.2",
    files: &[(
        "bin/libxess.dll",
        "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
    )],
};

impl Runtime {
    /// The SHA-256 of the cached file called `name`, if this runtime has one.
    pub fn sha256_of(&self, name: &str) -> Option<&'static str> {
        self.files
            .iter()
            .find(|(path, _)| file_name(path) == name)
            .map(|(_, sha256)| *sha256)
    }
}

/// The last component of a path in an archive.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
