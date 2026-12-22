#include <dx/linalg.h>
ByteAddressBuffer input : register(t0);
RWByteAddressBuffer output : register(u0);
[numthreads(32,1,1)]
void main(uint tid : SV_GroupThreadID) {
    using MatA = dx::linalg::Matrix<dx::linalg::ComponentType::F32, 16, 16, dx::linalg::MatrixUse::A, dx::linalg::MatrixScope::Wave>;
    using MatB = dx::linalg::Matrix<dx::linalg::ComponentType::F32, 16, 16, dx::linalg::MatrixUse::B, dx::linalg::MatrixScope::Wave>;
    using MatC = dx::linalg::Matrix<dx::linalg::ComponentType::F32, 16, 16, dx::linalg::MatrixUse::Accumulator, dx::linalg::MatrixScope::Wave>;
    MatA a = MatA::Load(input, 0, 0, dx::linalg::MatrixLayout::RowMajor);
    MatB b = MatB::Load(input, 1024, 0, dx::linalg::MatrixLayout::RowMajor);
    MatC c = dx::linalg::Multiply(a, b);
    c.MultiplyAccumulate(a, b);
    c.Store(output, 0, 0, dx::linalg::MatrixLayout::RowMajor);
    c.InterlockedAccumulate(output, 2048, 0, dx::linalg::MatrixLayout::RowMajor);
    dx::linalg::InterlockedAccumulate<64>(output, 4096, (vector<float, 16>)0);
}
