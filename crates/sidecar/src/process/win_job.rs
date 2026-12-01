//! Windows Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) 및
//! CREATE_NO_WINDOW(0x08000000) 기반 자식 프로세스 슈퍼바이저.
//!
//! Linux/macOS에서도 경고 없이 컴파일되도록 플랫폼 분기를 정리한다.

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(not(windows))]
const CREATE_NO_WINDOW: u32 = 0;

#[derive(Debug, Clone, Copy)]
pub struct ChildProcessOptions {
    pub creation_flags: u32,
    pub assign_job: bool,
}

impl Default for ChildProcessOptions {
    fn default() -> Self {
        Self {
            creation_flags: CREATE_NO_WINDOW,
            assign_job: cfg!(windows),
        }
    }
}

/// 자식 CLI를 콘솔 창 없이 실행하는 프로세스 빌더.
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Job Object 핸들. 앱이 소유하는 단일 Job Object를 통해 모든 자식 프로세스를 관리한다.
pub struct JobObject {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _private: (),
}

// SAFETY: Windows HANDLE는 생성/할당/CloseHandle 수명주기를 JobObject가 단독 소유한다.
#[cfg(windows)]
unsafe impl Send for JobObject {}
#[cfg(windows)]
unsafe impl Sync for JobObject {}

impl JobObject {
    #[cfg(windows)]
    pub fn new() -> Result<Self, crate::error::AppError> {
        use windows::core::PCWSTR;
        use windows::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|e| {
            crate::error::AppError::Unknown {
                raw_detail: format!("CreateJobObjectW failed: {e}"),
                message: "failed to create job object for child processes".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            }
        })?;

        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };

        unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .map_err(|_| crate::error::AppError::Unknown {
                raw_detail: "SetInformationJobObject failed".into(),
                message: "failed to set job object kill-on-close limit".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;
        }

        Ok(Self { handle })
    }

    #[cfg(not(windows))]
    pub fn new() -> Result<Self, crate::error::AppError> {
        Ok(Self { _private: () })
    }

    #[cfg(windows)]
    pub fn assign_process(
        &self,
        process_handle: windows::Win32::Foundation::HANDLE,
    ) -> Result<(), crate::error::AppError> {
        use windows::Win32::System::JobObjects::AssignProcessToJobObject;

        unsafe {
            AssignProcessToJobObject(self.handle, process_handle).map_err(|_| {
                crate::error::AppError::Unknown {
                    raw_detail: "AssignProcessToJobObject failed".into(),
                    message: "failed to assign child process to job object".into(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                }
            })
        }
    }

    #[cfg(not(windows))]
    pub fn assign_process(&self, _pid: u32) -> Result<(), crate::error::AppError> {
        Ok(())
    }
}

impl Drop for JobObject {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}
