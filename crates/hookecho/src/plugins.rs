//! External-process plugins: run a command, read a placefile off its stdout, draw it.
//!
//! The plugin API is a text format the app already renders and a handful of environment
//! variables. That buys language independence (a plugin is a Python script, a shell one-liner, a
//! Go binary), OS-level isolation, and zero new dependencies or binary weight — an embedded Lua
//! or WASM runtime would have cost a sandbox surface or tens of megabytes in the APK for a
//! capability nobody asked for yet. `// ponytail: mlua is the upgrade path if plugins ever need
//! in-process access to radar moments rather than just the view.`
//!
//! **Trust model:** the user typed the command, so it runs with the user's own privileges — the
//! same trust as a shell alias. The output cap and the timeout are hygiene against a plugin that
//! wedges or floods, not a claim that a hostile plugin is contained. Don't add plugins you
//! wouldn't run by hand.
//!
//! Desktop only: Android can't execute downloaded programs from app storage.

/// Largest stdout we'll read from a plugin. A placefile this size already has more items than
/// the map can usefully show; past it something has gone wrong and we stop rather than swell.
#[cfg(not(target_os = "android"))]
const MAX_OUTPUT: usize = 10 * 1024 * 1024;
/// How long a plugin gets before it's killed. Refresh cadences are seconds to minutes, so a
/// plugin that can't answer in ten seconds is hung, not slow.
#[cfg(not(target_os = "android"))]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What the app tells a plugin about the view it's drawing for.
#[derive(Debug, Clone, PartialEq)]
pub struct Context {
    pub site: String,
    /// `min_lon,min_lat,max_lon,max_lat`.
    pub bbox: (f64, f64, f64, f64),
    /// The instant on screen — the archive time when scrubbing, so a plugin can answer for then.
    pub time: chrono::DateTime<chrono::Utc>,
    pub product: String,
    /// The newest scan is on screen and it is recent: `time` is about now.
    pub live: bool,
}

impl Context {
    /// The environment a plugin is handed. Names are part of the plugin API: don't rename them
    /// without a matching note in docs/plugins.md.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let (w, s, e, n) = self.bbox;
        vec![
            ("HOOKECHO_SITE", self.site.clone()),
            ("HOOKECHO_BBOX", format!("{w},{s},{e},{n}")),
            ("HOOKECHO_TIME", self.time.to_rfc3339()),
            ("HOOKECHO_PRODUCT", self.product.clone()),
            ("HOOKECHO_LIVE", if self.live { "1" } else { "0" }.into()),
        ]
    }
}

/// Ends the plugin's whole process group unless disarmed. Killing the plugin alone leaves what it
/// started (`sh -c "a | b"`) running, one more copy with every refresh.
#[cfg(all(unix, not(target_os = "android")))]
struct Group(Option<rustix::process::Pid>);

#[cfg(all(unix, not(target_os = "android")))]
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

/// Run one plugin and parse its stdout as a placefile.
#[cfg(not(target_os = "android"))]
pub async fn run(
    command: &str,
    args: &[String],
    ctx: &Context,
) -> anyhow::Result<wxdata::placefile::Placefile> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    let mut cmd = tokio::process::Command::new(command);
    // ponytail: tokio Command, same CREATE_NO_WINDOW flag inline — a generic trait for one site
    // isn't worth it.
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // A plugin that outlives its refresh would pile up copies of itself.
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    for (k, v) in ctx.env() {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("could not run {command}: {e}"))?;

    // Dropped with this future too, when the app gives up on the run.
    #[cfg(unix)]
    let mut group = Group(
        child
            .id()
            .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
    );

    let mut out = Vec::new();
    let mut err = Vec::new();
    let (so, se) = (child.stdout.take(), child.stderr.take());
    let read = async {
        // Both at once: a plugin blocked on a full stderr never gets to its placefile.
        futures_util::future::try_join(
            async {
                if let Some(so) = so {
                    // `take` caps the read itself, so a plugin that never stops writing can't
                    // grow us.
                    so.take(MAX_OUTPUT as u64).read_to_end(&mut out).await?;
                }
                std::io::Result::Ok(())
            },
            async {
                if let Some(mut se) = se {
                    (&mut se).take(64 * 1024).read_to_end(&mut err).await?;
                    tokio::io::copy(&mut se, &mut tokio::io::sink()).await?;
                }
                Ok(())
            },
        )
        .await?;
        child.wait().await
    };
    let status = match tokio::time::timeout(TIMEOUT, read).await {
        Ok(r) => r?,
        Err(_) => {
            let _ = child.start_kill();
            anyhow::bail!("{command} did not finish within {}s", TIMEOUT.as_secs());
        }
    };
    #[cfg(unix)]
    {
        group.0 = None; // its id is free for another process now
    }
    if !status.success() {
        let err = String::from_utf8_lossy(&err);
        let tail = err.lines().next_back().unwrap_or("no output on stderr");
        anyhow::bail!("{command} exited with {status}: {tail}");
    }
    let text = String::from_utf8_lossy(&out);
    let pf = wxdata::placefile::parse(&text);
    // A plugin that runs cleanly but draws nothing is almost always a broken plugin, and saying
    // so beats an overlay that silently isn't there.
    anyhow::ensure!(
        !pf.items.is_empty(),
        "{command} produced no placefile items ({} bytes of output)",
        out.len()
    );
    Ok(pf)
}

/// Android has no way to execute a user-supplied program from app storage.
#[cfg(target_os = "android")]
pub async fn run(
    command: &str,
    _args: &[String],
    _ctx: &Context,
) -> anyhow::Result<wxdata::placefile::Placefile> {
    anyhow::bail!("plugins are desktop-only ({command} not run)")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_os = "android"))]
    use std::time::Duration;

    fn ctx() -> Context {
        Context {
            site: "KTLX".into(),
            bbox: (-98.0, 34.0, -96.0, 36.0),
            time: chrono::DateTime::parse_from_rfc3339("2013-05-20T20:15:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc),
            product: "REF".into(),
            live: false,
        }
    }

    #[test]
    fn env_is_the_documented_shape() {
        let e = ctx().env();
        let get = |k: &str| e.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
        assert_eq!(get("HOOKECHO_SITE").unwrap(), "KTLX");
        assert_eq!(get("HOOKECHO_BBOX").unwrap(), "-98,34,-96,36");
        assert_eq!(get("HOOKECHO_TIME").unwrap(), "2013-05-20T20:15:00+00:00");
        assert_eq!(get("HOOKECHO_PRODUCT").unwrap(), "REF");
        assert_eq!(get("HOOKECHO_LIVE").unwrap(), "0");
    }

    #[cfg(not(target_os = "android"))]
    fn test_command(unix: &str, windows: &str) -> (&'static str, Vec<String>) {
        #[cfg(windows)]
        {
            let _ = unix;
            (
                "powershell.exe",
                vec![
                    "-NoLogo".into(),
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    windows.into(),
                ],
            )
        }
        #[cfg(not(windows))]
        {
            let _ = windows;
            ("sh", vec!["-c".into(), unix.into()])
        }
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn runs_a_plugin_and_reads_its_placefile() {
        // Echoes the site back, which also proves the environment arrived.
        let (command, args) = test_command(
            "printf 'Title: %s\\nColor: 255 0 0\\nLine: 2, 0\\n 35, -97\\n 36, -96\\nEnd:\\n' \"$HOOKECHO_SITE\"",
            r#"[Console]::WriteLine("Title: $env:HOOKECHO_SITE`nColor: 255 0 0`nLine: 2, 0`n 35, -97`n 36, -96`nEnd:")"#,
        );
        let pf = run(command, &args, &ctx()).await.unwrap();
        assert_eq!(pf.title, "KTLX");
        assert_eq!(pf.items.len(), 1);
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn a_hung_plugin_is_killed_not_waited_on() {
        let started = std::time::Instant::now();
        let (command, args) = test_command("exec sleep 600", "Start-Sleep -Seconds 600");
        let err = run(command, &args, &ctx()).await.unwrap_err();
        assert!(err.to_string().contains("did not finish"), "{err}");
        assert!(started.elapsed() < TIMEOUT + Duration::from_secs(5));
    }

    /// What a hung plugin started ends with it, and one that answers is not held up meanwhile.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_hung_plugin_takes_its_children_with_it_and_holds_nobody_up() {
        let dir = std::env::temp_dir().join(format!("hookecho-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let beat = dir.join("beat");
        let slow = [
            "-c".to_string(),
            format!(
                "(while :; do echo x >> '{}'; sleep 0.1; done) & wait",
                beat.display()
            ),
        ];
        let quick = [
            "-c".to_string(),
            "printf 'Line: 2, 0\\n 35, -97\\n 36, -96\\nEnd:\\n'".into(),
        ];
        let c = ctx();
        let started = std::time::Instant::now();
        let (hung, answered) = futures_util::join!(run("sh", &slow, &c), async {
            let r = run("sh", &quick, &c).await;
            (r, started.elapsed())
        });
        assert_eq!(answered.0.unwrap().items.len(), 1);
        assert!(answered.1 < Duration::from_secs(5), "{:?}", answered.1);
        assert!(hung.unwrap_err().to_string().contains("did not finish"));
        let len = || std::fs::metadata(&beat).unwrap().len();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after = len();
        assert!(after > 0);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(len(), after, "its child still runs");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// More than a pipe holds on stderr, and not all of it text, before the placefile.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_noisy_plugin_still_gets_to_its_placefile() {
        let args = [
            "-c".to_string(),
            "head -c 300000 /dev/zero | tr '\\0' '\\377' >&2; \
             printf 'Line: 2, 0\\n 35, -97\\n 36, -96\\nEnd:\\n'"
                .into(),
        ];
        assert_eq!(run("sh", &args, &ctx()).await.unwrap().items.len(), 1);
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn a_failing_plugin_reports_its_stderr() {
        let (command, args) = test_command(
            "echo boom >&2; exit 3",
            "[Console]::Error.WriteLine('boom'); exit 3",
        );
        let err = run(command, &args, &ctx()).await.unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn a_missing_command_is_an_error_not_a_panic() {
        assert!(run("hookecho-no-such-command", &[], &ctx()).await.is_err());
    }
}
