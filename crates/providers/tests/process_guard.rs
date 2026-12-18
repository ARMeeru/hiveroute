//! Process-tree termination contract: dropping a provider I/O handle kills the child tree.

use hive_providers::process::ProcessIo;
use std::process::Command;
use std::time::Duration;

fn pid_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist");
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines().any(|l| {
            l.split(',')
                .nth(1)
                .map(|f| f.trim().trim_matches('"') == pid.to_string())
                .unwrap_or(false)
        })
    }
    #[cfg(not(windows))]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

#[test]
fn process_tree_guard_kills_child_on_drop() {
    #[cfg(windows)]
    let cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", "ping -n 30 127.0.0.1 > nul"]);
        c
    };
    #[cfg(not(windows))]
    let cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 30"]);
        c
    };
    let io = ProcessIo::spawn(cmd).expect("spawn sleeper");
    let pid = io.child.id();
    std::thread::sleep(Duration::from_millis(120));
    assert!(pid_alive(pid), "child should be running before drop");
    drop(io);
    // Wait briefly for the OS to reap the terminated process.
    let mut alive = true;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(50));
        if !pid_alive(pid) {
            alive = false;
            break;
        }
    }
    assert!(!alive, "process {pid} survived ProcessIo drop");
}
