def _release_version_env_impl(ctx):
    version = ctx.var.get("code_index_version", "")
    out = ctx.actions.declare_file(ctx.label.name + ".env")
    ctx.actions.write(
        output = out,
        content = "CODE_INDEX_VERSION={}\n".format(version) if version else "",
    )
    return [DefaultInfo(files = depset([out]))]

release_version_env = rule(
    implementation = _release_version_env_impl,
)
