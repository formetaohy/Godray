cbuffer Frame : register(b0) {
    int left;
    int pad0[3];
    int right;
    int pad1[3];
    int scale;
    int pad2[3];
};

int main(nointerpolation int selector : TEXCOORD0) : SV_Target {
    int value;
    if (selector > 0) {
        value = left;
    } else {
        value = right;
    }
    return value * scale;
}
