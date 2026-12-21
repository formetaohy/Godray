use lampas_environment::Component;

use crate::{Error, InitComponent};

pub(crate) fn run(components: Option<&[InitComponent]>) -> Result<String, Error> {
    let root = lampas_environment::required_directory()?;
    let components = match components {
        Some(requested) => {
            let mut unique = Vec::new();
            for requested in requested {
                let component = Component::from(*requested);
                if !unique.contains(&component) {
                    unique.push(component);
                }
            }
            unique
        }
        None => lampas_provision::supported_components(),
    };
    let outcomes = lampas_provision::initialize(&root, &components)?;
    let mut output = format!("env {}\n", root.display());
    for outcome in outcomes {
        output.push_str(&format!(
            "{} {} {}\n",
            outcome.component.name(),
            outcome.status.name(),
            outcome.path.display()
        ));
    }
    Ok(output)
}
