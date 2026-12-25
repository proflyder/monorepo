use windows::core::PWSTR;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn fill(target: &mut [u16], text: &str) {
    let room = target.len().saturating_sub(1);
    let mut used = 0;
    for letter in text.chars() {
        let end = used + letter.len_utf16();
        if end > room {
            break;
        }
        letter.encode_utf16(&mut target[used..end]);
        used = end;
    }
    target[used..].fill(0);
}

pub fn pointer(text: &mut [u16]) -> PWSTR {
    PWSTR(text.as_mut_ptr())
}
