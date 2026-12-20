#[cfg(target_os = "macos")]
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static REGISTER: extern "C" fn() = register;

#[cfg(target_os = "macos")]
extern "C" fn register() {
    bulb_engine::saver::register(bulb_engine::registry);
}
