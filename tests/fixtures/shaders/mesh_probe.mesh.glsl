#version 460
#extension GL_EXT_mesh_shader : require

layout(local_size_x = 3, local_size_y = 1, local_size_z = 1) in;
layout(triangles) out;
layout(max_vertices = 3, max_primitives = 1) out;

layout(location = 0) out vec4 outColor[];

void main()
{
    uint meshlet = gl_WorkGroupID.x;
    uint vertex = gl_LocalInvocationIndex;
    SetMeshOutputsEXT(3, 1);
    vec3 base = vec3(float(meshlet) * 0.25, float(meshlet) * -0.5, float(meshlet) * 1.5 + 0.125);
    vec3 corner = vec3(float(vertex) * 0.5 + 0.0625, float(vertex) * -0.25 + 0.03125, float(vertex) + 1.0);
    gl_MeshVerticesEXT[vertex].gl_Position = vec4(base + corner, 1.0);
    outColor[vertex] = vec4(
        float(meshlet * 3 + vertex) * 0.125 + 0.5,
        float(vertex) * 0.3 + 0.1,
        float(meshlet) * 0.7 + 0.05,
        1.0);
    gl_PrimitiveTriangleIndicesEXT[0] = uvec3(0, 1, 2);
}
