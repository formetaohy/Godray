use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{
    Error, Options, confirm, external_state_file, plan_header, remove_state_file, success_line,
};

const PATH_LINE: &str = "export PATH=\"$HOME/.local/bin:$PATH\"";
const FISH_PATH_LINE: &str = "fish_add_path \"$HOME/.local/bin\"";

enum Action {
    RemoveWrapper(PathBuf),
    EditProfile {
        path: PathBuf,
        content: Vec<u8>,
        line: &'static str,
    },
    RemoveState(PathBuf),
    RemoveInstall(PathBuf),
}

impl Action {
    fn describe(&self) -> String {
        match self {
            Self::RemoveWrapper(path) | Self::RemoveState(path) | Self::RemoveInstall(path) => {
                format!("remove {}", path.display())
            }
            Self::EditProfile { path, line, .. } => {
                format!("remove line {line:?} from {}", path.display())
            }
        }
    }
}

pub(crate) fn run(install_dir: &Path, options: Options) -> Result<String, Error> {
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or(Error::MissingHomeDirectory)?;
    let actions = plan(install_dir, &home)?;
    if options.dry_run {
        let mut output = plan_header(install_dir);
        for action in &actions {
            output.push_str(&action.describe());
            output.push('\n');
        }
        return Ok(output);
    }
    if !options.yes && !confirm(install_dir)? {
        return Ok("uninstall cancelled\n".to_owned());
    }
    for action in actions {
        match action {
            Action::RemoveWrapper(path) => fs::remove_file(path)?,
            Action::EditProfile { path, content, .. } => fs::write(path, content)?,
            Action::RemoveState(path) => remove_state_file(&path)?,
            Action::RemoveInstall(path) => fs::remove_dir_all(path)?,
        }
    }
    Ok(success_line(install_dir))
}

fn plan(install_dir: &Path, home: &Path) -> Result<Vec<Action>, Error> {
    let mut actions = Vec::new();
    let wrapper = home.join(".local").join("bin").join("godray");
    let expected = format!(
        "#!/bin/sh\nexec \"{}\" \"$@\"\n",
        install_dir.join("godray").display()
    );
    match fs::read(&wrapper) {
        Ok(actual) => {
            if actual != expected.as_bytes() {
                return Err(Error::UnexpectedWrapper { path: wrapper });
            }
            actions.push(Action::RemoveWrapper(wrapper));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let profiles = [
        (home.join(".zshrc"), PATH_LINE),
        (home.join(".bashrc"), PATH_LINE),
        (home.join(".profile"), PATH_LINE),
        (
            home.join(".config").join("fish").join("config.fish"),
            FISH_PATH_LINE,
        ),
    ];
    for (path, line) in profiles {
        match fs::read(&path) {
            Ok(content) => {
                if let Some(updated) = remove_line(&content, line.as_bytes()) {
                    actions.push(Action::EditProfile {
                        path,
                        content: updated,
                        line,
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(path) = external_state_file(install_dir) {
        actions.push(Action::RemoveState(path));
    }
    actions.push(Action::RemoveInstall(install_dir.to_path_buf()));
    Ok(actions)
}

fn remove_line(content: &[u8], target: &[u8]) -> Option<Vec<u8>> {
    let mut changed = false;
    let mut output = Vec::with_capacity(content.len());
    for line in content.split_inclusive(|byte| *byte == b'\n') {
        let body = line.strip_suffix(b"\n").unwrap_or(line);
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        if body == target {
            changed = true;
        } else {
            output.extend_from_slice(line);
        }
    }
    changed.then_some(output)
}
