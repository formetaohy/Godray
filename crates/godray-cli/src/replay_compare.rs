use std::path::Path;

use crate::Error;

#[derive(Clone, Copy)]
pub(crate) enum ReplayApi {
    Direct3D12,
    Direct3D11,
    OpenGL,
}

impl ReplayApi {
    const fn name(self) -> &'static str {
        match self {
            Self::Direct3D12 => "Direct3D 12",
            Self::Direct3D11 => "Direct3D 11",
            Self::OpenGL => "OpenGL",
        }
    }

    fn validation_error(self, count: usize, messages: String) -> Error {
        match self {
            Self::Direct3D12 => Error::Direct3DValidation { count, messages },
            Self::Direct3D11 => Error::Direct3D11Validation { count, messages },
            Self::OpenGL => Error::OpenGLValidation { count, messages },
        }
    }
}

pub(crate) struct ValidationSummary<'a> {
    pub errors: usize,
    pub messages: &'a [String],
}

pub(crate) struct ComparisonSummary<'a> {
    pub resources: usize,
    pub bytes: u64,
    pub differing: u64,
    pub tolerated: u64,
    pub differing_resources: &'a [u32],
    pub images: &'a [godray_image::ImageDifferenceRecord],
    pub identical: bool,
    pub proven: bool,
    pub warnings: &'a [String],
    pub validation: Option<ValidationSummary<'a>>,
}

pub(crate) struct ReplayText<'a> {
    pub api: ReplayApi,
    pub capture: &'a Path,
    pub frame: u32,
    pub boundary: Option<u32>,
    pub image: Option<String>,
    pub no_compare: bool,
    pub out: Option<&'a Path>,
    pub overrides: &'a [String],
    pub comparison: ComparisonSummary<'a>,
}

pub(crate) fn render(context: ReplayText<'_>) -> Result<String, Error> {
    let comparison = &context.comparison;
    let unresolved = comparison.differing.saturating_sub(comparison.tolerated);
    let compare = context.boundary.is_none() && !context.no_compare && context.overrides.is_empty();
    let mut text = format!(
        "replay {}\napi {}\nframe {}\n",
        context.capture.display(),
        context.api.name(),
        context.frame
    );
    if let Some(event) = context.boundary {
        text.push_str(&format!("boundary {event}\n"));
    }
    if let Some(line) = context.image {
        text.push_str(&line);
    }
    if compare {
        text.push_str(&format!(
            "resources {}\nbytes {}\n",
            comparison.resources, comparison.bytes
        ));
    }
    if context.boundary.is_some() {
        text.push_str("compare notApplicable boundary\n");
    } else if context.no_compare {
        text.push_str("compare skipped\n");
    } else if !context.overrides.is_empty() {
        text.push_str("compare skipped\n");
        text.push_str(
            "warning content comparison skipped because replay overrides replace captured data\n",
        );
    } else if unresolved > 0 {
        text.push_str(&format!(
            "compare differs bytes={} resources={}\n",
            unresolved,
            comparison.differing_resources.len()
        ));
        for id in comparison.differing_resources {
            text.push_str(&format!("compare resource #{id} differs\n"));
        }
        if comparison.tolerated > 0 {
            text.push_str(&format!("compare tolerated={}\n", comparison.tolerated));
        }
    } else if !comparison.proven {
        text.push_str("compare unproven\n");
    } else if comparison.identical {
        text.push_str("compare identical\n");
    } else {
        text.push_str(&format!(
            "compare equivalent tolerated={} bytes={}\n",
            comparison.tolerated, comparison.bytes
        ));
    }
    crate::replay_image::text(&mut text, comparison.images);
    for line in context.overrides {
        text.push_str(line);
    }
    if let Some(path) = context.out {
        text.push_str(&format!("output {}\n", path.display()));
    }
    let mut failure_error = None;
    if let Some(validation) = &comparison.validation {
        text.push_str(&format!("validation errors {}\n", validation.errors));
        for message in validation.messages {
            text.push_str(&format!("validation {message}\n"));
        }
        if validation.errors > 0 {
            failure_error = Some(
                context
                    .api
                    .validation_error(validation.errors, validation.messages.join("\n")),
            );
        }
    }
    for warning in comparison.warnings {
        text.push_str(&format!("warning {warning}\n"));
    }
    if failure_error.is_none() && compare && !(comparison.proven && unresolved == 0) {
        failure_error = failure(unresolved, comparison.bytes, comparison.proven);
    }
    match failure_error {
        Some(error) => Err(error.with_output(text)),
        None => Ok(text),
    }
}

fn failure(unresolved: u64, total: u64, proven: bool) -> Option<Error> {
    if unresolved > 0 {
        Some(Error::ReplayMismatch {
            differing: unresolved,
            total,
        })
    } else if !proven {
        Some(Error::ReplayNoBytes)
    } else {
        None
    }
}
