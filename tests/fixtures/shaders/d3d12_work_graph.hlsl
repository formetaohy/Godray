struct Params {
    uint base;
    uint extra;
    uint mode;
    uint padding;
};

struct EntryRecord {
    uint value;
};

struct LeafRecord {
    uint value;
};

ConstantBuffer<Params> params : register(b0);
RWStructuredBuffer<uint> output : register(u0);
StructuredBuffer<uint> auditInput : register(t0, space1);
RWStructuredBuffer<uint> localOutput : register(u2);

cbuffer LocalParams : register(b1) {
    uint localBase;
    uint localScale;
};

[Shader("node")]
[NodeLaunch("broadcasting")]
[NodeIsProgramEntry]
[NodeDispatchGrid(1, 1, 1)]
[NumThreads(1, 1, 1)]
void EntryNode(
    DispatchNodeInputRecord<EntryRecord> input,
    [MaxRecords(2)] NodeOutput<LeafRecord> LeafNode,
    uint tid : SV_DispatchThreadID)
{
    EntryRecord record = input.Get();
    uint index = record.value + tid;
    output[index] = params.base + index;
    ThreadNodeOutputRecords<LeafRecord> leaf = LeafNode.GetThreadNodeOutputRecords(1);
    leaf.Get().value = index;
    leaf.OutputComplete();
}

[Shader("node")]
[NodeLaunch("broadcasting")]
[NodeDispatchGrid(1, 1, 1)]
[NumThreads(1, 1, 1)]
[NodeLocalRootArgumentsTableIndex(0)]
void LeafNode(
    DispatchNodeInputRecord<LeafRecord> input,
    uint tid : SV_DispatchThreadID)
{
    uint index = input.Get().value + tid;
    localOutput[index] = localBase + index * localScale;
    output[32 + index] = localBase + localScale;
}

[Shader("node")]
[NodeLaunch("thread")]
[NodeIsProgramEntry]
void AuditNode(ThreadNodeInputRecord<EntryRecord> input)
{
    uint value = input.Get().value;
    if (value == 0xffffu) {
        output[64] = auditInput[0];
    }
}
