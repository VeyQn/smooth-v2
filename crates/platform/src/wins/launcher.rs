//! Explorer can show Start during a fullscreen handoff without leaving
//! StartMenuExperienceHost in the foreground. Observe the shell's own
//! visibility signal, independently of the keyboard and foreground hooks.
use super::Change;
use crate::Post;
use windows::core::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

#[implement(IAppVisibilityEvents)]
struct Listener(Post<Change>);

impl IAppVisibilityEvents_Impl for Listener_Impl {
    fn AppVisibilityOnMonitorChanged(&self, _: HMONITOR, _: MONITOR_APP_VISIBILITY, _: MONITOR_APP_VISIBILITY) -> Result<()> {
        Ok(())
    }

    fn LauncherVisibilityChange(&self, _: BOOL) -> Result<()> {
        // The notification can wait in the queue through a second key tap.
        // Query the current state on the UI thread before acting on it.
        (self.0)(Change::Launcher);
        Ok(())
    }
}

pub struct Launcher {
    shell: IAppVisibility,
    cookie: Option<u32>,
}

impl Launcher {
    pub fn connect(post: Post<Change>) -> Result<Self> {
        unsafe {
            let shell: IAppVisibility = CoCreateInstance(&AppVisibility, None, CLSCTX_INPROC_SERVER)?;
            let events: IAppVisibilityEvents = Listener(post).into();
            let cookie = shell.Advise(&events).ok();
            Ok(Self { shell, cookie })
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { self.shell.IsLauncherVisible() }.is_ok_and(|v| v.as_bool())
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        if let Some(cookie) = self.cookie {
            let _ = unsafe { self.shell.Unadvise(cookie) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_close_both_recheck_the_live_menu_without_handling_monitor_events() -> Result<()> {
        let (tx, rx) = std::sync::mpsc::channel();
        let listener: IAppVisibilityEvents = Listener(std::sync::Arc::new(move |e| tx.send(e).unwrap())).into();
        unsafe {
            listener.AppVisibilityOnMonitorChanged(HMONITOR::default(), MAV_NO_APP_VISIBLE, MAV_APP_VISIBLE)?;
            assert!(rx.try_recv().is_err());
            for visible in [true, false, true, false] {
                listener.LauncherVisibilityChange(visible)?;
                assert_eq!(rx.try_recv(), Ok(Change::Launcher));
            }
        }
        Ok(())
    }
}
