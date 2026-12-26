use std::io;

const WIN32_FACILITY: u32 = 0x8007_0000;

pub fn failure(error: &windows::core::Error) -> io::Error {
    let code = error.code().0.cast_unsigned();
    let code = if code & 0xFFFF_0000 == WIN32_FACILITY {
        code & 0xFFFF
    } else {
        code
    };
    io::Error::from_raw_os_error(code.cast_signed())
}
