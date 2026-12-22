struct InputRecord {
    uint value;
};

RWStructuredBuffer<uint> Output : register(u0);

[Shader("node")]
[NodeLaunch("broadcasting")]
[NodeIsProgramEntry]
[NodeDispatchGrid(1, 1, 1)]
[NumThreads(1, 1, 1)]
void EntryNode(DispatchNodeInputRecord<InputRecord> input, uint tid : SV_DispatchThreadID)
{
    uint value = input.Get().value;
    if (value == 0xffffffffu) {
        return;
    }
    Output[value + tid] = 17u;
}
