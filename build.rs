fn main() {
    println!("cargo:rerun-if-changed=vendor/yespower");
    cc::Build::new()
        .include("vendor/yespower")
        .files(["vendor/yespower/yespower-opt.c", "vendor/yespower/sha256.c", "vendor/yespower/nfm.c"])
        .flag_if_supported("/std:c11")
        .opt_level(3)
        .compile("nfm_yespower");
}
