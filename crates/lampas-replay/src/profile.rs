use std::collections::BTreeMap;

use ash::vk;
use lampas_model::profile::{CounterValue, ProfileKind, pipeline_statistics};

use crate::error::{Error, check};

const POOL_CAPACITY: u32 = 256;
const TOTAL_STATISTICS: usize = 11;
const GRAPHICS_STATISTICS: usize = 10;
const COMPUTE_STATISTICS: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatisticSet {
    Graphics,
    Compute,
}

impl StatisticSet {
    fn flags(self) -> vk::QueryPipelineStatisticFlags {
        match self {
            Self::Graphics => {
                vk::QueryPipelineStatisticFlags::INPUT_ASSEMBLY_VERTICES
                    | vk::QueryPipelineStatisticFlags::INPUT_ASSEMBLY_PRIMITIVES
                    | vk::QueryPipelineStatisticFlags::VERTEX_SHADER_INVOCATIONS
                    | vk::QueryPipelineStatisticFlags::GEOMETRY_SHADER_INVOCATIONS
                    | vk::QueryPipelineStatisticFlags::GEOMETRY_SHADER_PRIMITIVES
                    | vk::QueryPipelineStatisticFlags::CLIPPING_INVOCATIONS
                    | vk::QueryPipelineStatisticFlags::CLIPPING_PRIMITIVES
                    | vk::QueryPipelineStatisticFlags::FRAGMENT_SHADER_INVOCATIONS
                    | vk::QueryPipelineStatisticFlags::TESSELLATION_CONTROL_SHADER_PATCHES
                    | vk::QueryPipelineStatisticFlags::TESSELLATION_EVALUATION_SHADER_INVOCATIONS
            }
            Self::Compute => vk::QueryPipelineStatisticFlags::COMPUTE_SHADER_INVOCATIONS,
        }
    }

    const fn fields(self) -> usize {
        match self {
            Self::Graphics => GRAPHICS_STATISTICS,
            Self::Compute => COMPUTE_STATISTICS,
        }
    }

    fn values(self, fields: &[u64]) -> [u64; TOTAL_STATISTICS] {
        let mut values = [0u64; TOTAL_STATISTICS];
        match self {
            Self::Graphics => values[..GRAPHICS_STATISTICS].copy_from_slice(fields),
            Self::Compute => values[GRAPHICS_STATISTICS] = fields[0],
        }
        values
    }
}

#[derive(Clone, Copy)]
struct CounterMark {
    pool: usize,
    query: u32,
    set: StatisticSet,
    kind: ProfileKind,
}

#[derive(Clone, Copy)]
pub struct Mark {
    pool: usize,
    start: u32,
    count: u32,
    counters: Option<CounterMark>,
}

struct Pool {
    query: vk::QueryPool,
    capacity: u32,
    used: u32,
    fields: usize,
}

pub struct Profiler {
    pools: Vec<Pool>,
    statistic_pools: Vec<Pool>,
    marks: BTreeMap<u32, Mark>,
    period: f64,
    limit: u32,
    counters: bool,
}

#[derive(Clone, Debug)]
pub struct Sample {
    pub event: u32,
    pub nanos: Option<f64>,
    pub counters: Vec<CounterValue>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileData {
    pub samples: Vec<Sample>,
    pub captured: Option<lampas_frame::counters::CapturedCounters>,
    pub diagnostics: Vec<String>,
}

fn allocate(
    pools: &mut Vec<Pool>,
    device: &ash::Device,
    queries: u32,
    query_type: vk::QueryType,
    statistics: vk::QueryPipelineStatisticFlags,
    fields: usize,
) -> Result<(usize, u32), Error> {
    for (index, pool) in pools.iter_mut().enumerate() {
        if pool.fields == fields && pool.capacity - pool.used >= queries {
            let start = pool.used;
            pool.used += queries;
            return Ok((index, start));
        }
    }
    let capacity = POOL_CAPACITY;
    let info = vk::QueryPoolCreateInfo::default()
        .query_type(query_type)
        .query_count(capacity)
        .pipeline_statistics(statistics);
    let query = check("vkCreateQueryPool", unsafe {
        device.create_query_pool(&info, None)
    })?;
    pools.push(Pool {
        query,
        capacity,
        used: queries,
        fields,
    });
    Ok((pools.len() - 1, 0))
}

fn read_results(device: &ash::Device, pools: &[Pool]) -> Result<Vec<Vec<u64>>, Error> {
    let mut values = Vec::with_capacity(pools.len());
    for pool in pools {
        let slot = pool.fields + 1;
        let mut data = vec![0u64; pool.used as usize * slot];
        let flags = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY;
        let result = unsafe {
            (device.fp_v1_0().get_query_pool_results)(
                device.handle(),
                pool.query,
                0,
                pool.used,
                data.len() * std::mem::size_of::<u64>(),
                data.as_mut_ptr().cast(),
                (slot * std::mem::size_of::<u64>()) as vk::DeviceSize,
                flags,
            )
        };
        match result {
            vk::Result::SUCCESS | vk::Result::NOT_READY => {}
            source => {
                return Err(Error::Vulkan {
                    call: "vkGetQueryPoolResults",
                    source,
                });
            }
        }
        values.push(data);
    }
    Ok(values)
}

impl Profiler {
    pub fn new(period: f32, counters: bool) -> Self {
        Self {
            pools: Vec::new(),
            statistic_pools: Vec::new(),
            marks: BTreeMap::new(),
            period: f64::from(period),
            limit: POOL_CAPACITY,
            counters,
        }
    }

    pub fn take(
        &mut self,
        device: &ash::Device,
        event: u32,
        count: u32,
        kind: Option<ProfileKind>,
        family: u32,
        family_flags: vk::QueueFlags,
    ) -> Result<Mark, Error> {
        let queries = count.saturating_mul(2);
        if queries == 0 || queries > self.limit {
            return Err(Error::ProfileUnsupported(format!(
                "event {event} needs {queries} timestamp queries, but this device allows at most {} in one pool",
                self.limit
            )));
        }
        let (pool, start) = allocate(
            &mut self.pools,
            device,
            queries,
            vk::QueryType::TIMESTAMP,
            vk::QueryPipelineStatisticFlags::empty(),
            1,
        )?;
        let counters = match kind {
            Some(kind @ (ProfileKind::Draw | ProfileKind::Dispatch)) if self.counters => {
                let set = match kind {
                    ProfileKind::Draw => {
                        if !family_flags.contains(vk::QueueFlags::GRAPHICS) {
                            return Err(Error::ProfileUnsupported(format!(
                                "event {event} uses graphics pipeline statistics, but queue family {family} does not support graphics"
                            )));
                        }
                        StatisticSet::Graphics
                    }
                    ProfileKind::Dispatch => {
                        if !family_flags.contains(vk::QueueFlags::COMPUTE) {
                            return Err(Error::ProfileUnsupported(format!(
                                "event {event} uses compute pipeline statistics, but queue family {family} does not support compute"
                            )));
                        }
                        StatisticSet::Compute
                    }
                    ProfileKind::Pass | ProfileKind::Copy | ProfileKind::Clear => unreachable!(),
                };
                let (pool, query) = allocate(
                    &mut self.statistic_pools,
                    device,
                    1,
                    vk::QueryType::PIPELINE_STATISTICS,
                    set.flags(),
                    set.fields(),
                )?;
                Some(CounterMark {
                    pool,
                    query,
                    set,
                    kind,
                })
            }
            _ => None,
        };
        let mark = Mark {
            pool,
            start,
            count,
            counters,
        };
        self.marks.insert(event, mark);
        Ok(mark)
    }

    pub fn begin(&self, device: &ash::Device, buffer: vk::CommandBuffer, mark: Mark) {
        self.write(device, buffer, mark, mark.start);
        if let Some(counters) = mark.counters {
            let pool = self.statistic_pools[counters.pool].query;
            unsafe {
                device.cmd_begin_query(
                    buffer,
                    pool,
                    counters.query,
                    vk::QueryControlFlags::empty(),
                );
            }
        }
    }

    pub fn end(&self, device: &ash::Device, buffer: vk::CommandBuffer, mark: Mark) {
        if let Some(counters) = mark.counters {
            let pool = self.statistic_pools[counters.pool].query;
            unsafe {
                device.cmd_end_query(buffer, pool, counters.query);
            }
        }
        self.write(device, buffer, mark, mark.start + mark.count);
    }

    fn write(&self, device: &ash::Device, buffer: vk::CommandBuffer, mark: Mark, query: u32) {
        let pool = self.pools[mark.pool].query;
        unsafe {
            device.cmd_write_timestamp(buffer, vk::PipelineStageFlags::ALL_COMMANDS, pool, query);
        }
    }

    pub fn reset(&self, device: &ash::Device, buffer: vk::CommandBuffer) {
        for pool in self.pools.iter().chain(&self.statistic_pools) {
            unsafe {
                device.cmd_reset_query_pool(buffer, pool.query, 0, pool.used.max(1));
            }
        }
    }

    pub fn finish(self, device: &ash::Device) -> Result<ProfileData, Error> {
        let values = read_results(device, &self.pools)?;
        let statistic_values = read_results(device, &self.statistic_pools)?;
        let mut samples = Vec::with_capacity(self.marks.len());
        for (event, mark) in &self.marks {
            let data = &values[mark.pool];
            let start = mark.start as usize * 2;
            let end = (mark.start + mark.count) as usize * 2;
            let available = data
                .get(start + 1)
                .zip(data.get(end + 1))
                .is_some_and(|(start, end)| *start != 0 && *end != 0);
            let nanos = if available {
                data[end].saturating_sub(data[start]) as f64 * self.period
            } else {
                0.0
            };
            let counters = match mark.counters {
                Some(counters) => {
                    let fields = counters.set.fields();
                    let slot = fields + 1;
                    let data = &statistic_values[counters.pool];
                    let base = counters.query as usize * slot;
                    let ready = data.get(base + fields).copied().unwrap_or(0) != 0;
                    match data.get(base..base + fields) {
                        Some(values) if ready => {
                            pipeline_statistics(&counters.set.values(values), counters.kind)
                        }
                        _ => Vec::new(),
                    }
                }
                None => Vec::new(),
            };
            samples.push(Sample {
                event: *event,
                nanos: available.then_some(nanos),
                counters,
            });
        }
        for pool in self.pools.into_iter().chain(self.statistic_pools) {
            unsafe { device.destroy_query_pool(pool.query, None) };
        }
        Ok(ProfileData {
            samples,
            captured: None,
            diagnostics: Vec::new(),
        })
    }
}
