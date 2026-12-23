use std::path::{Path, PathBuf};

pub const WALLPAPER_TASK: &str = "Bulb\\Wallpaper";
pub const LOCKSCREEN_TASK: &str = "Bulb\\LockScreen";
pub const AGENT_LABEL: &str = "home.bulb.engine";

#[must_use]
pub fn launch_arguments(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Vec<std::ffi::OsString> {
    args.into_iter()
        .filter(|a| !a.to_string_lossy().starts_with("-psn_"))
        .collect()
}

#[must_use]
pub fn kickstart_target(uid: &str) -> String {
    format!("gui/{uid}/{AGENT_LABEL}")
}

#[must_use]
pub fn not_installed_hint(exe: &Path) -> String {
    format!(
        "Bulb runs as a desktop wallpaper from its launch agent; install it with: '{}' install",
        exe.display()
    )
}

#[must_use]
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

pub const WALLPAPER_MINUTES: u32 = 1;

#[must_use]
pub fn wallpaper_arguments(config: &Path) -> String {
    format!(
        "--config \"{}\" run --wallpaper --supervised",
        config.display()
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task<'a> {
    pub user: &'a str,
    pub author: &'a str,
    pub exe: &'a Path,
    pub args: &'a str,
    pub minutes: u32,
    pub description: &'a str,
    pub time_limit: &'a str,
}

#[must_use]
pub fn task_xml(t: &Task) -> String {
    let user = xml_escape(t.user);
    let author = xml_escape(t.author);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Author>{author}</Author><Description>{desc}</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Repetition><Interval>PT{minutes}M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition></LogonTrigger></Triggers>
<Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><AllowHardTerminate>true</AllowHardTerminate><StartWhenAvailable>true</StartWhenAvailable><RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable><IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings><AllowStartOnDemand>true</AllowStartOnDemand><Enabled>true</Enabled><Hidden>false</Hidden><RunOnlyIfIdle>false</RunOnlyIfIdle><WakeToRun>false</WakeToRun><ExecutionTimeLimit>{limit}</ExecutionTimeLimit><Priority>7</Priority></Settings>
<Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>{args}</Arguments></Exec></Actions>
</Task>
"#,
        minutes = t.minutes.clamp(1, 1440),
        desc = xml_escape(t.description),
        limit = xml_escape(t.time_limit),
        exe = xml_escape(&t.exe.to_string_lossy()),
        args = xml_escape(t.args),
    )
}

#[must_use]
pub fn account_name(domain: &str, name: &str) -> String {
    if domain.is_empty() {
        name.to_owned()
    } else {
        format!("{domain}\\{name}")
    }
}

#[must_use]
pub fn task_user<'a>(sid: Option<&'a str>, name: &'a str) -> &'a str {
    sid.filter(|s| s.starts_with("S-1-")).unwrap_or(name)
}

#[must_use]
pub fn utf16_with_bom(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[must_use]
pub fn launch_agent_plist(exe: &Path, args: &[&str], log: &Path) -> String {
    let program: String = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(args.iter().map(|a| (*a).to_owned()))
        .map(|a| format!("<string>{}</string>", xml_escape(&a)))
        .collect();
    let log = xml_escape(&log.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
<key>Label</key><string>{AGENT_LABEL}</string>
<key>ProgramArguments</key><array>{program}</array>
<key>AssociatedBundleIdentifiers</key><array><string>{AGENT_LABEL}</string></array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ProcessType</key><string>Interactive</string>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>ThrottleInterval</key><integer>10</integer>
<key>StandardErrorPath</key><string>{log}</string>
<key>StandardOutPath</key><string>{log}</string>
</dict>
</plist>
"#
    )
}

pub fn retry<T, E>(
    attempts: u32,
    pause: std::time::Duration,
    mut step: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    let mut left = attempts.max(1);
    loop {
        match step() {
            Ok(v) => return Ok(v),
            Err(e) if left <= 1 => return Err(e),
            Err(_) => {
                left -= 1;
                std::thread::sleep(pause);
            }
        }
    }
}

#[must_use]
pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

pub const SIGN_IDENTITY_ENV: &str = "BULB_SIGN_IDENTITY";
pub const DEFAULT_SIGN_IDENTITY: &str = "Bulb Local Code Signing";
pub const APP_IDENTIFIER: &str = "home.bulb.engine";
pub const SAVER_IDENTIFIER: &str = "home.bulb.saver";

#[must_use]
pub fn sign_identity_name(env: Option<String>) -> String {
    env.filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SIGN_IDENTITY.to_owned())
}

#[must_use]
pub fn has_signing_identity(find_identity_output: &str, name: &str) -> bool {
    let quoted = format!("\"{name}\"");
    find_identity_output
        .lines()
        .any(|line| line.contains(&quoted) && !line.contains("CSSMERR_"))
}

#[must_use]
pub fn is_adhoc_signature(codesign_display: &str) -> bool {
    codesign_display
        .lines()
        .any(|line| line.trim() == "Signature=adhoc")
}

#[must_use]
pub fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.parent()?.parent()?.parent()?;
    let is_app = bundle
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"));
    is_app.then(|| bundle.to_path_buf())
}

pub const SAVER_BUNDLE: &str = "Bulb.saver";

#[must_use]
pub fn bundled_saver(exe: &Path) -> Option<PathBuf> {
    let contents = exe.parent()?.parent()?;
    Some(contents.join("Resources").join(SAVER_BUNDLE))
}

#[must_use]
pub fn installed_saver(home: &Path) -> PathBuf {
    home.join("Library/Screen Savers").join(SAVER_BUNDLE)
}

pub fn uninstall_result(left: &[String]) -> anyhow::Result<()> {
    anyhow::ensure!(
        left.is_empty(),
        "uninstall left something behind:\n{}",
        left.join("\n")
    );
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn run(cmd: &str, args: &[&std::ffi::OsStr]) -> anyhow::Result<()> {
    let out = std::process::Command::new(cmd).args(args).output()?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    if !stdout.is_empty() {
        crate::logfile::say(&stdout);
    }
    anyhow::ensure!(
        out.status.success(),
        "{cmd} failed ({}): {stderr}",
        out.status
    );
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
fn migrate_config(config: &Path) -> anyhow::Result<()> {
    if config.exists() {
        return Ok(());
    }
    let Some(found) = crate::migrate::find_wallpaper_engine() else {
        return Ok(());
    };
    let dir = config.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let token_file = (!found.token.is_empty()).then(|| dir.join("hud.token"));
    if let Some(f) = &token_file {
        crate::lockscreen::atomic_write(f, found.token.as_bytes())?;
    }
    let text = crate::migrate::render_toml(&found, token_file.as_deref());
    crate::lockscreen::atomic_write(config, text.as_bytes())?;
    crate::logfile::say(&format!(
        "migrated Wallpaper Engine settings into {}",
        config.display()
    ));
    Ok(())
}

#[cfg(windows)]
pub mod platform {
    use super::*;
    use std::ffi::OsStr;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    struct Account {
        sid: Option<String>,
        name: String,
    }

    fn wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn account() -> anyhow::Result<Account> {
        use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
        use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows::Win32::Security::{
            GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        use windows::core::PWSTR;
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token)?;
            let mut size = 0u32;
            GetTokenInformation(token, TokenUser, None, 0, &raw mut size).ok();
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let got = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                size,
                &raw mut size,
            );
            CloseHandle(token).ok();
            got?;
            let psid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut text = PWSTR::null();
            let sid = ConvertSidToStringSidW(psid, &raw mut text).ok().map(|()| {
                let s = text.to_string().unwrap_or_default();
                let _ = LocalFree(Some(HLOCAL(text.0.cast())));
                s
            });
            let mut name = [0u16; 256];
            let mut domain = [0u16; 256];
            let (mut name_len, mut domain_len) = (256u32, 256u32);
            let mut kind = SID_NAME_USE::default();
            LookupAccountSidW(
                None,
                psid,
                Some(PWSTR(name.as_mut_ptr())),
                &raw mut name_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &raw mut domain_len,
                &raw mut kind,
            )?;
            Ok(Account {
                sid,
                name: account_name(&wide(&domain), &wide(&name)),
            })
        }
    }

    const RENAME_ATTEMPTS: u32 = 10;
    const RENAME_PAUSE: Duration = Duration::from_millis(300);
    const EXIT_GRACE: Duration = Duration::from_secs(5);
    const POLL_STEP: Duration = Duration::from_millis(200);

    fn image_of(pid: u32) -> Option<PathBuf> {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        };
        use windows::core::PWSTR;
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let got = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &raw mut len,
            );
            CloseHandle(handle).ok();
            got.ok()?;
            Some(PathBuf::from(String::from_utf16_lossy(
                &buf[..len as usize],
            )))
        }
    }

    fn running(exe: &Path) -> Vec<u32> {
        use windows::Win32::System::ProcessStatus::EnumProcesses;
        let mut pids = vec![0u32; 4096];
        let mut bytes = 0u32;
        let size = (pids.len() * size_of::<u32>()) as u32;
        if unsafe { EnumProcesses(pids.as_mut_ptr(), size, &raw mut bytes) }.is_err() {
            return Vec::new();
        }
        pids.truncate(bytes as usize / size_of::<u32>());
        let me = std::process::id();
        pids.into_iter()
            .filter(|&pid| pid != 0 && pid != me)
            .filter(|&pid| image_of(pid).is_some_and(|p| same_path(&p, exe)))
            .collect()
    }

    fn kill(pid: u32) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
            WaitForSingleObject,
        };
        unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                if TerminateProcess(handle, 1).is_ok() {
                    WaitForSingleObject(handle, 5000);
                }
                CloseHandle(handle).ok();
            }
        }
    }

    fn stop_installed(exe: &Path) {
        for name in [WALLPAPER_TASK, LOCKSCREEN_TASK] {
            run(
                "schtasks.exe",
                &[OsStr::new("/End"), OsStr::new("/TN"), OsStr::new(name)],
            )
            .ok();
        }
        let deadline = Instant::now() + EXIT_GRACE;
        let mut left = running(exe);
        while !left.is_empty() && Instant::now() < deadline {
            std::thread::sleep(POLL_STEP);
            left = running(exe);
        }
        for pid in &left {
            crate::logfile::say(&format!("stopping bulb-engine process {pid}"));
            kill(*pid);
        }
    }

    fn install_dir() -> anyhow::Result<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
        Ok(PathBuf::from(base).join("Programs").join("Bulb"))
    }

    fn register(name: &str, xml: &str) -> anyhow::Result<()> {
        let file = std::env::temp_dir().join(format!("bulb-task-{}.xml", std::process::id()));
        std::fs::write(&file, utf16_with_bom(xml))?;
        let result = run(
            "schtasks.exe",
            &[
                OsStr::new("/Create"),
                OsStr::new("/F"),
                OsStr::new("/TN"),
                OsStr::new(name),
                OsStr::new("/XML"),
                file.as_os_str(),
            ],
        );
        std::fs::remove_file(&file).ok();
        result
    }

    fn remove_task(name: &str) -> anyhow::Result<()> {
        let known = std::process::Command::new("schtasks.exe")
            .args(["/Query", "/TN", name])
            .output()?
            .status
            .success();
        if !known {
            return Ok(());
        }
        run(
            "schtasks.exe",
            &[
                OsStr::new("/Delete"),
                OsStr::new("/F"),
                OsStr::new("/TN"),
                OsStr::new(name),
            ],
        )
    }

    fn remove_folder(dir: &Path) -> std::io::Result<()> {
        retry(
            RENAME_ATTEMPTS,
            RENAME_PAUSE,
            || match std::fs::remove_dir_all(dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
        )
    }

    pub fn install(config: &Path, lock_minutes: u32, lock_screen: bool) -> anyhow::Result<()> {
        let dir = install_dir()?;
        std::fs::create_dir_all(&dir)?;
        let exe = dir.join("bulb-engine.exe");
        let current = std::env::current_exe()?;
        if !same_path(&current, &exe) {
            stop_installed(&exe);
            let staged = dir.join("bulb-engine.exe.new");
            std::fs::copy(&current, &staged)?;
            retry(RENAME_ATTEMPTS, RENAME_PAUSE, || {
                std::fs::rename(&staged, &exe)
            })
            .map_err(|e| anyhow::anyhow!("replacing {} failed: {e}", exe.display()))?;
        }
        migrate_config(config)?;
        let account = account()?;
        let user = task_user(account.sid.as_deref(), &account.name);
        register(
            WALLPAPER_TASK,
            &task_xml(&Task {
                user,
                author: &account.name,
                exe: &exe,
                args: &wallpaper_arguments(config),
                minutes: WALLPAPER_MINUTES,
                description: "Bulb wallpaper behind the desktop icons",
                time_limit: "PT0S",
            }),
        )?;
        if lock_screen {
            let lock_args = format!("--config \"{}\" lockscreen --once", config.display());
            register(
                LOCKSCREEN_TASK,
                &task_xml(&Task {
                    user,
                    author: &account.name,
                    exe: &exe,
                    args: &lock_args,
                    minutes: lock_minutes,
                    description: "Bulb lock screen snapshot",
                    time_limit: "PT5M",
                }),
            )?;
        } else {
            remove_task(LOCKSCREEN_TASK)?;
        }
        run(
            "schtasks.exe",
            &[
                OsStr::new("/Run"),
                OsStr::new("/TN"),
                OsStr::new(WALLPAPER_TASK),
            ],
        )?;
        crate::logfile::say(&format!("installed {}", exe.display()));
        Ok(())
    }

    pub fn uninstall() -> anyhow::Result<()> {
        let dir = install_dir()?;
        let current = std::env::current_exe()?;
        let mut left: Vec<String> = [WALLPAPER_TASK, LOCKSCREEN_TASK]
            .iter()
            .filter_map(|name| Some(format!("task {name}: {:#}", remove_task(name).err()?)))
            .collect();
        stop_installed(&dir.join("bulb-engine.exe"));
        if current.starts_with(&dir) {
            left.push(format!(
                "{}: this program runs from it, delete the folder by hand",
                dir.display()
            ));
        } else if let Err(e) = remove_folder(&dir) {
            left.push(format!("{}: {e}", dir.display()));
        }
        uninstall_result(&left)?;
        crate::logfile::say("uninstalled; the config stays in place");
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub mod platform {
    use super::*;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    fn home() -> anyhow::Result<PathBuf> {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("HOME is not set"))
    }

    fn plist_path() -> anyhow::Result<PathBuf> {
        Ok(home()?
            .join("Library/LaunchAgents")
            .join(format!("{AGENT_LABEL}.plist")))
    }

    fn uid() -> String {
        std::process::Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    }

    fn domain() -> String {
        format!("gui/{}", uid())
    }

    pub fn launched_without_arguments() -> anyhow::Result<()> {
        let plist = plist_path()?;
        if !plist.exists() {
            let hint = not_installed_hint(&std::env::current_exe()?);
            crate::logfile::say(&hint);
            return Ok(());
        }
        crate::logfile::info("launched without arguments; kickstarting the launch agent");
        run(
            "launchctl",
            &[
                OsStr::new("kickstart"),
                OsStr::new(&kickstart_target(&uid())),
            ],
        )
    }

    pub fn install(config: &Path, _lock_minutes: u32, _lock_screen: bool) -> anyhow::Result<()> {
        migrate_config(config)?;
        let exe = std::env::current_exe()?;
        let plist = plist_path()?;
        let log = home()?.join("Library/Logs/bulb-engine.stderr.log");
        let config_text = config.to_string_lossy();
        let text = launch_agent_plist(
            &exe,
            &["--config", &config_text, "run", "--wallpaper"],
            &log,
        );
        if let Some(dir) = plist.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::lockscreen::atomic_write(&plist, text.as_bytes())?;
        ensure_stable_signature(&exe);
        install_saver(&exe)?;
        let d = domain();
        run(
            "launchctl",
            &[OsStr::new("bootout"), OsStr::new(&d), plist.as_os_str()],
        )
        .ok();
        run(
            "launchctl",
            &[OsStr::new("bootstrap"), OsStr::new(&d), plist.as_os_str()],
        )?;
        crate::logfile::say(&format!("installed {}", plist.display()));
        Ok(())
    }

    fn command_text(cmd: &str, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new(cmd).args(args).output().ok()?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Some(text)
    }

    fn ensure_stable_signature(exe: &Path) {
        let Some(app) = app_bundle(exe) else {
            return;
        };
        let app_text = app.to_string_lossy().into_owned();
        let adhoc =
            command_text("codesign", &["-dv", &app_text]).is_some_and(|t| is_adhoc_signature(&t));
        if !adhoc {
            return;
        }
        let identity = sign_identity_name(std::env::var(SIGN_IDENTITY_ENV).ok());
        let available = command_text("security", &["find-identity", "-v", "-p", "codesigning"])
            .is_some_and(|t| has_signing_identity(&t, &identity));
        if !available {
            crate::logfile::say(&format!(
                "{} is ad-hoc signed and the \"{identity}\" certificate is missing; the screen recording grant will not survive a rebuild (see the macOS signing section in the README)",
                app.display()
            ));
            return;
        }
        let saver = app.join("Contents/Resources").join(SAVER_BUNDLE);
        let mut targets = Vec::new();
        if saver.is_dir() {
            targets.push((saver, SAVER_IDENTIFIER));
        }
        targets.push((app.clone(), APP_IDENTIFIER));
        for (target, identifier) in targets {
            let result = run(
                "codesign",
                &[
                    OsStr::new("--force"),
                    OsStr::new("--sign"),
                    OsStr::new(&identity),
                    OsStr::new("--identifier"),
                    OsStr::new(identifier),
                    OsStr::new("--timestamp=none"),
                    target.as_os_str(),
                ],
            );
            if let Err(e) = result {
                crate::logfile::error(&format!("re-signing {}: {e:#}", target.display()));
                return;
            }
        }
        crate::logfile::say(&format!("signed {} with \"{identity}\"", app.display()));
    }

    fn install_saver(exe: &Path) -> anyhow::Result<()> {
        let Some(source) = bundled_saver(exe).filter(|p| p.is_dir()) else {
            crate::logfile::info("no Bulb.saver next to the binary; screen saver skipped");
            return Ok(());
        };
        let target = installed_saver(&home()?);
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        run("ditto", &[source.as_os_str(), target.as_os_str()])?;
        crate::logfile::say(&format!("installed {}", target.display()));
        Ok(())
    }

    pub fn uninstall() -> anyhow::Result<()> {
        let plist = plist_path()?;
        run(
            "launchctl",
            &[
                OsStr::new("bootout"),
                OsStr::new(&domain()),
                plist.as_os_str(),
            ],
        )
        .ok();
        if plist.exists() {
            std::fs::remove_file(&plist)?;
        }
        let saver = installed_saver(&home()?);
        if saver.exists() {
            std::fs::remove_dir_all(&saver)?;
            crate::logfile::say(&format!("removed {}", saver.display()));
        }
        if let Err(e) = crate::host::mac_pictures::restore_originals() {
            crate::logfile::error(&format!("restoring desktop pictures: {e:#}"));
        }
        crate::logfile::say("uninstalled; the config stays in place");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_services_arguments_are_dropped() {
        let args = ["bulb-engine", "-psn_0_12345"].map(std::ffi::OsString::from);
        assert_eq!(
            launch_arguments(args),
            vec![std::ffi::OsString::from("bulb-engine")]
        );
        let run = ["bulb-engine", "run", "--wallpaper"].map(std::ffi::OsString::from);
        assert_eq!(launch_arguments(run.clone()), run.to_vec());
    }

    #[test]
    fn stable_signing_helpers() {
        assert_eq!(sign_identity_name(None), DEFAULT_SIGN_IDENTITY);
        assert_eq!(sign_identity_name(Some(" ".into())), DEFAULT_SIGN_IDENTITY);
        assert_eq!(sign_identity_name(Some("Mine".into())), "Mine");
        let listing = "  1) 0123ABCD \"Bulb Local Code Signing\"\n     1 valid identities found\n";
        assert!(has_signing_identity(listing, DEFAULT_SIGN_IDENTITY));
        assert!(!has_signing_identity(listing, "Other"));
        assert!(!has_signing_identity(
            "  1) 0123ABCD \"Bulb Local Code Signing\" (CSSMERR_TP_NOT_TRUSTED)",
            DEFAULT_SIGN_IDENTITY
        ));
        assert!(is_adhoc_signature(
            "Identifier=home.bulb.engine\nSignature=adhoc\n"
        ));
        assert!(!is_adhoc_signature("Authority=Bulb Local Code Signing\n"));
        assert_eq!(
            app_bundle(Path::new(
                "/Applications/Bulb.app/Contents/MacOS/bulb-engine"
            )),
            Some(PathBuf::from("/Applications/Bulb.app"))
        );
        assert_eq!(app_bundle(Path::new("/usr/local/bin/bulb-engine")), None);
    }

    #[test]
    fn uninstall_fails_when_something_stays() {
        assert!(uninstall_result(&[]).is_ok());
        let left = ["Bulb: access denied".to_owned()];
        let error = uninstall_result(&left).unwrap_err().to_string();
        assert!(error.contains("Bulb: access denied"));
    }

    #[test]
    fn kickstart_targets_the_user_agent() {
        assert_eq!(kickstart_target("501"), "gui/501/home.bulb.engine");
        assert!(
            not_installed_hint(Path::new(
                "/Applications/Bulb.app/Contents/MacOS/bulb-engine"
            ))
            .contains("bulb-engine' install")
        );
    }

    #[test]
    fn saver_lives_in_app_resources_and_user_screen_savers() {
        assert_eq!(
            bundled_saver(Path::new(
                "/Applications/Bulb.app/Contents/MacOS/bulb-engine"
            )),
            Some(PathBuf::from(
                "/Applications/Bulb.app/Contents/Resources/Bulb.saver"
            ))
        );
        assert_eq!(bundled_saver(Path::new("bulb-engine")), None);
        assert_eq!(
            installed_saver(Path::new("/Users/u")),
            PathBuf::from("/Users/u/Library/Screen Savers/Bulb.saver")
        );
    }

    const SAVER_PLIST: &str = include_str!("../../macos/Saver-Info.plist");

    #[test]
    fn saver_plist_names_the_registered_class() {
        let class = format!(
            "<key>NSPrincipalClass</key><string>{}</string>",
            "BulbSaverView"
        );
        assert!(SAVER_PLIST.contains(&class));
        assert!(SAVER_PLIST.contains("<key>CFBundleExecutable</key><string>Bulb</string>"));
        assert!(SAVER_PLIST.contains("<string>BNDL</string>"));
    }

    #[test]
    fn escapes_xml() {
        assert_eq!(xml_escape(r#"a&b<c>"d'"#), "a&amp;b&lt;c&gt;&quot;d&apos;");
    }

    #[test]
    fn wallpaper_task_starts_at_logon_and_comes_back_within_a_minute() {
        let xml = task_xml(&Task {
            user: "S-1-5-21-1-2-3-1001",
            author: "PC\\user",
            exe: Path::new("C:\\Users\\user\\AppData\\Local\\Programs\\Bulb\\bulb-engine.exe"),
            args: &wallpaper_arguments(Path::new("C:\\a b\\engine.toml")),
            minutes: WALLPAPER_MINUTES,
            description: "d",
            time_limit: "PT0S",
        });
        assert!(xml.contains(
            "<LogonTrigger><Enabled>true</Enabled><UserId>S-1-5-21-1-2-3-1001</UserId><Repetition><Interval>PT1M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition></LogonTrigger>"
        ));
        assert!(xml.contains("<Author>PC\\user</Author>"));
        assert!(xml.contains("<Principal id=\"Author\"><UserId>S-1-5-21-1-2-3-1001</UserId>"));
        assert!(xml.contains(
            "<LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel>"
        ));
        assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(
            xml.contains("--config &quot;C:\\a b\\engine.toml&quot; run --wallpaper --supervised")
        );
    }

    #[test]
    fn lock_task_repeats() {
        let xml = task_xml(&Task {
            user: "u",
            author: "u",
            exe: Path::new("x.exe"),
            args: "lockscreen --once",
            minutes: 0,
            description: "d",
            time_limit: "PT5M",
        });
        assert!(xml.contains("<Repetition><Interval>PT1M</Interval>"));
    }

    #[test]
    fn task_user_prefers_sid_over_name() {
        assert_eq!(account_name("PC", "pl"), "PC\\pl");
        assert_eq!(account_name("", "pl"), "pl");
        assert_eq!(task_user(Some("S-1-5-21-9"), "PC\\pl"), "S-1-5-21-9");
        assert_eq!(task_user(Some(""), "PC\\pl"), "PC\\pl");
        assert_eq!(task_user(None, "PC\\pl"), "PC\\pl");
    }

    #[test]
    fn utf16_has_bom() {
        assert_eq!(utf16_with_bom("A"), vec![0xFF, 0xFE, b'A', 0]);
    }

    #[test]
    fn plist_lists_arguments() {
        let p = launch_agent_plist(
            Path::new("/Applications/Bulb.app/Contents/MacOS/bulb-engine"),
            &["run", "--wallpaper"],
            Path::new("/tmp/l&g"),
        );
        assert!(p.contains("<string>/Applications/Bulb.app/Contents/MacOS/bulb-engine</string><string>run</string><string>--wallpaper</string>"));
        assert!(p.contains(AGENT_LABEL));
        assert!(p.contains("/tmp/l&amp;g"));
        assert!(p.contains("<key>LimitLoadToSessionType</key><string>Aqua</string>"));
        assert!(p.contains(
            "<key>AssociatedBundleIdentifiers</key><array><string>home.bulb.engine</string></array>"
        ));
        assert!(p.contains("<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>"));
    }

    const APP_PLIST: &str = include_str!("../../macos/Info.plist");

    fn plist_string(plist: &str, key: &str) -> Option<String> {
        let tag = format!("<key>{key}</key><string>");
        let start = plist.find(&tag)? + tag.len();
        let len = plist[start..].find("</string>")?;
        Some(plist[start..start + len].to_owned())
    }

    #[test]
    fn app_plist_explains_every_privacy_prompt() {
        assert_eq!(
            plist_string(APP_PLIST, "CFBundleIdentifier").as_deref(),
            Some(AGENT_LABEL)
        );
        let local = plist_string(APP_PLIST, "NSLocalNetworkUsageDescription").unwrap_or_default();
        assert!(local.contains("local network"), "{local}");
        let screen = plist_string(APP_PLIST, "NSScreenCaptureUsageDescription").unwrap_or_default();
        assert!(
            screen.contains("Screen &amp; System Audio Recording"),
            "{screen}"
        );
        assert!(screen.contains("audio"), "{screen}");
        assert!(plist_string(APP_PLIST, "NSAudioCaptureUsageDescription").is_some());
    }

    #[test]
    fn retry_stops_on_success_or_after_attempts() {
        let mut calls = 0;
        let got: Result<u32, &str> = retry(5, std::time::Duration::ZERO, || {
            calls += 1;
            if calls < 3 { Err("busy") } else { Ok(calls) }
        });
        assert_eq!(got, Ok(3));
        let mut calls = 0;
        let got: Result<(), &str> = retry(4, std::time::Duration::ZERO, || {
            calls += 1;
            Err("denied")
        });
        assert_eq!((got, calls), (Err("denied"), 4));
    }

    #[test]
    fn windows_paths_compare_without_case() {
        assert!(same_path(
            Path::new("C:\\Users\\u\\Programs\\Bulb\\bulb-engine.exe"),
            Path::new("c:\\users\\U\\programs\\bulb\\BULB-ENGINE.EXE")
        ));
        assert!(!same_path(Path::new("a.exe"), Path::new("b.exe")));
    }
}
