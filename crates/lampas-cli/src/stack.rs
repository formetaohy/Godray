use lampas_core::CallStack;

use crate::Error;

pub fn text(kind: &str, id: u32, stack: Option<&CallStack>) -> Result<String, Error> {
    let Some(stack) = stack.filter(|stack| !stack.is_empty()) else {
        return Err(Error::MissingStack {
            target: format!("{kind} {id}"),
        });
    };
    let mut output = format!("{kind} {id} stack {}\n", stack.frames.len());
    for frame in &stack.frames {
        output.push_str(&format!("  {}+0x{:x}\n", frame.module, frame.offset));
    }
    Ok(output)
}
