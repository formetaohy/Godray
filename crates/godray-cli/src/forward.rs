use std::path::{Path, PathBuf};

use crate::Error;

pub(crate) struct Upload {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
}

pub(crate) struct Pull {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
    pub(crate) force: bool,
}

pub(crate) struct DirectoryPull {
    pub(crate) host: PathBuf,
    pub(crate) remote: String,
    pub(crate) force: bool,
}

pub(crate) struct Plan {
    pub(crate) arguments: Vec<String>,
    pub(crate) uploads: Vec<Upload>,
    pub(crate) pulls: Vec<Pull>,
    pub(crate) directories: Vec<DirectoryPull>,
    pub(crate) replacements: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
pub(crate) enum RemoteLayout {
    Android,
    Relay,
}

impl RemoteLayout {
    fn path(self, token: &str, suffix: &str) -> String {
        match self {
            Self::Android => format!("{}{token}{suffix}", crate::android_replay::HELPER_FILES),
            Self::Relay => format!("{token}{suffix}"),
        }
    }

    pub(crate) fn custom_oracle_error(self) -> Error {
        match self {
            Self::Android => Error::Android(
                "custom minimize oracles run on the host and cannot replay an Android capture on its device; use the built-in replay oracle"
                    .to_owned(),
            ),
            Self::Relay => Error::Forward(
                "custom minimize oracles run on the host and cannot replay a remote capture; use the built-in replay oracle"
                    .to_owned(),
            ),
        }
    }
}

pub(crate) struct Builder {
    token: String,
    layout: RemoteLayout,
    pub(crate) arguments: Vec<String>,
    pub(crate) uploads: Vec<Upload>,
    pub(crate) pulls: Vec<Pull>,
    pub(crate) directories: Vec<DirectoryPull>,
    pub(crate) replacements: Vec<(String, String)>,
}

impl Builder {
    pub(crate) fn new(token: &str, layout: RemoteLayout) -> Self {
        Self {
            token: token.to_owned(),
            layout,
            arguments: Vec::new(),
            uploads: Vec::new(),
            pulls: Vec::new(),
            directories: Vec::new(),
            replacements: Vec::new(),
        }
    }

    pub(crate) fn arg(&mut self, value: impl Into<String>) {
        self.arguments.push(value.into());
    }

    pub(crate) fn frame(&mut self, frame: Option<u32>) {
        if let Some(frame) = frame {
            self.arg("--frame");
            self.arg(frame.to_string());
        }
    }

    pub(crate) fn flag(&mut self, enabled: bool, flag: &str) {
        if enabled {
            self.arg(flag);
        }
    }

    pub(crate) fn value<T: ToString>(&mut self, flag: &str, value: Option<T>) {
        if let Some(value) = value {
            self.arg(flag);
            self.arg(value.to_string());
        }
    }

    pub(crate) fn upload(&mut self, path: &Path, suffix: &str) -> String {
        let remote = self.layout.path(&self.token, suffix);
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.uploads.push(Upload {
            host: path.to_path_buf(),
            remote: remote.clone(),
        });
        remote
    }

    pub(crate) fn input(&mut self, path: &Path) -> String {
        self.upload(path, &format!("-input-{}", self.uploads.len()))
    }

    pub(crate) fn output(&mut self, path: &Path, force: bool) -> String {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| {
                !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
            .map(|extension| format!(".{extension}"))
            .unwrap_or_default();
        let remote = self.layout.path(
            &self.token,
            &format!("-output-{}{extension}", self.pulls.len()),
        );
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.pulls.push(Pull {
            host: path.to_path_buf(),
            remote: remote.clone(),
            force,
        });
        remote
    }

    pub(crate) fn directory(&mut self, path: &Path, force: bool) -> String {
        let remote = self.layout.path(
            &self.token,
            &format!("-output-dir-{}", self.directories.len()),
        );
        self.replacements
            .push((remote.clone(), path.display().to_string()));
        self.directories.push(DirectoryPull {
            host: path.to_path_buf(),
            remote: remote.clone(),
            force,
        });
        remote
    }

    pub(crate) fn build(mut self) -> Plan {
        self.replacements
            .sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
        Plan {
            arguments: self.arguments,
            uploads: self.uploads,
            pulls: self.pulls,
            directories: self.directories,
            replacements: self.replacements,
        }
    }
}

pub(crate) fn substitute(input: &str, replacements: &[(String, String)]) -> String {
    let mut output = input.to_owned();
    for (from, to) in replacements {
        output = output.replace(from, to);
    }
    output
}
