use godray_shader::reflect::ShaderStage;

#[derive(Clone, Debug)]
pub struct ShaderText {
    pub label: String,
    pub stage: String,
    pub stages: Vec<ShaderStage>,
    pub text: String,
}
