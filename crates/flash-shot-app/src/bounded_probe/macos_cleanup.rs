//! macOS 进程组清理核查。调用方必须先回收直接子进程。

use std::io;

/// XNU 可能跳过僵尸进程并返回 EPERM。仅在回收后确认原进程组已消失时接受结果。
pub(super) fn confirm_after_reap(pgid: u32, result: io::Result<()>) -> io::Result<()> {
    let Err(error) = result else {
        return Ok(());
    };
    if error.raw_os_error() != Some(libc::EPERM) {
        return Err(error);
    }
    let pgid = i32::try_from(pgid).map_err(io::Error::other)?;
    // SAFETY: 信号 0 只检查进程组是否存在。子进程已回收，不能再发送终止信号。
    if unsafe { libc::kill(-pgid, 0) } == -1
        && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    {
        Ok(())
    } else {
        Err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::confirm_after_reap;
    use std::{
        io,
        os::unix::process::CommandExt,
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    /// 测试进程在管道关闭后退出。失败时由持有者终止并回收。
    struct Member(Child);

    impl Member {
        fn start(group: i32) -> Self {
            Self(
                Command::new("/bin/sh")
                    .args(["-c", "read line"])
                    .process_group(group)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap(),
            )
        }

        fn finish(&mut self) {
            self.0.stdin.take();
            let deadline = Instant::now() + Duration::from_secs(3);
            while self.0.try_wait().unwrap().is_none() {
                assert!(Instant::now() < deadline, "child exit timed out");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for Member {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn permission_error() -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EPERM))
    }

    #[test]
    fn reaped_group_is_confirmed_only_when_absent() {
        let mut leader = Member::start(0);
        let pgid = leader.0.id();
        let mut remaining = Member::start(i32::try_from(pgid).unwrap());
        leader.finish();
        assert_eq!(
            confirm_after_reap(pgid, permission_error())
                .unwrap_err()
                .raw_os_error(),
            Some(libc::EPERM)
        );
        remaining.finish();
        assert!(confirm_after_reap(pgid, permission_error()).is_ok());
        let other = Err(io::Error::from_raw_os_error(libc::EACCES));
        assert_eq!(
            confirm_after_reap(pgid, other).unwrap_err().raw_os_error(),
            Some(libc::EACCES)
        );
    }
}
