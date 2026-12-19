load("@rules_android_ndk//:rules.bzl", "android_ndk_repository")

def _no_ndk_impl(rctx):
    rctx.file("BUILD.bazel", "")

_no_ndk_repository = repository_rule(implementation = _no_ndk_impl)

def _android_ndk_impl(module_ctx):
    if module_ctx.getenv("ANDROID_NDK_HOME"):
        android_ndk_repository(name = "androidndk", api_level = 26)
    else:
        _no_ndk_repository(name = "androidndk")
    return module_ctx.extension_metadata(reproducible = True)

android_ndk = module_extension(implementation = _android_ndk_impl)
