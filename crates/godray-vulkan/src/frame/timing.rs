use std::collections::BTreeMap;

use godray_core::ObjectId;
use godray_model::vulkan::{QueryKind, QueryResult};

use crate::frame::capture::Capture;
use crate::frame::graph::{Event, EventKind, Frame};

#[derive(Clone, Debug)]
pub struct Elapsed {
    pub event: u32,
    pub end_event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
    pub depth: u32,
    pub nanoseconds: f64,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub depth: u32,
    pub begin: u32,
    pub end: u32,
    pub start_nanoseconds: f64,
    pub nanoseconds: f64,
}

#[derive(Clone, Debug)]
pub struct Point {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
    pub nanoseconds: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Marker {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
}

#[derive(Clone, Debug)]
pub struct Counter {
    pub event: u32,
    pub label: String,
    pub pool: ObjectId,
    pub query: u32,
    pub depth: u32,
    pub statistics: Vec<(String, u64)>,
}

#[derive(Clone, Debug)]
pub struct Timing {
    pub device: Option<u32>,
    pub period: Option<f32>,
    pub valid_bits: Option<u32>,
    pub wall_clock_offset_nanoseconds: Option<i64>,
    pub max_deviation: Option<u64>,
    pub spans: Vec<Span>,
    pub elapsed: Vec<Elapsed>,
    pub points: Vec<Point>,
    pub counters: Vec<Counter>,
    pub unpaired: Vec<Marker>,
    pub unavailable: Vec<Marker>,
}

impl Timing {
    pub fn total_nanoseconds(&self) -> f64 {
        let mut intervals: Vec<(f64, f64)> = self
            .spans
            .iter()
            .filter(|span| span.nanoseconds.is_finite())
            .map(|span| {
                (
                    span.start_nanoseconds,
                    span.start_nanoseconds + span.nanoseconds,
                )
            })
            .collect();
        intervals.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut total = 0.0;
        let mut reach = f64::NEG_INFINITY;
        for (start, end) in intervals {
            if end <= reach {
                continue;
            }
            let begin = start.max(reach);
            total += end - begin;
            reach = end;
        }
        total
    }

    pub fn slowest(&self) -> Option<&Span> {
        self.spans
            .iter()
            .filter(|span| span.nanoseconds.is_finite())
            .reduce(|slowest, span| {
                if span.nanoseconds > slowest.nanoseconds {
                    span
                } else {
                    slowest
                }
            })
    }

    pub fn measure(capture: &Capture, frame: &Frame) -> Option<Self> {
        let anchor = capture.query_results.first();
        let device = anchor
            .map(|anchor| anchor.device)
            .or_else(|| capture.query_clocks.first().map(|clock| clock.device));
        let clock = match device {
            Some(device) => capture.query_clock(device),
            None => capture.query_clocks.first(),
        };
        let period = anchor
            .map(|anchor| anchor.period)
            .or_else(|| clock.map(|clock| clock.period));
        let valid_bits = anchor
            .map(|anchor| anchor.valid_bits)
            .or_else(|| clock.map(|clock| clock.valid_bits));
        let mut spans: Vec<Span> = Vec::new();
        let mut elapsed: Vec<Elapsed> = Vec::new();
        let mut points: Vec<Point> = Vec::new();
        let mut counters: Vec<Counter> = Vec::new();
        let mut unpaired: Vec<Marker> = Vec::new();
        let mut unavailable: Vec<Marker> = Vec::new();
        let resets = frame_resets(capture, frame);
        let mut pending_elapsed: BTreeMap<(ObjectId, u32), (usize, Marker)> = BTreeMap::new();
        for (index, event) in frame.events.iter().enumerate() {
            let Some(annotation) = event.query.as_ref() else {
                continue;
            };
            if event.kind != EventKind::Query {
                continue;
            }
            match annotation.kind {
                QueryKind::Timestamp => {
                    if annotation.phase != QueryPhase::Point {
                        unpaired.push(Marker {
                            event: index as u32,
                            label: annotation.label(),
                            pool: annotation.pool,
                            query: annotation.query,
                        });
                        continue;
                    }
                    points.push(Point {
                        event: index as u32,
                        label: annotation.label(),
                        pool: annotation.pool,
                        query: annotation.query,
                        nanoseconds: capture.query_elapsed(
                            frame.frame,
                            annotation.pool,
                            annotation.query,
                        ),
                    });
                }
                QueryKind::TimeElapsed => {
                    let marker = Marker {
                        event: index as u32,
                        label: annotation.label(),
                        pool: annotation.pool,
                        query: annotation.query,
                    };
                    match annotation.phase {
                        QueryPhase::Begin => {
                            if let Some((_, previous)) = pending_elapsed
                                .insert((annotation.pool, annotation.query), (index, marker))
                            {
                                unpaired.push(previous);
                            }
                        }
                        QueryPhase::End => {
                            let Some((begin_index, begin_marker)) =
                                pending_elapsed.remove(&(annotation.pool, annotation.query))
                            else {
                                unpaired.push(marker);
                                continue;
                            };
                            if reset_between(
                                begin_index,
                                index,
                                annotation.pool,
                                annotation.query,
                                frame,
                                &resets,
                            ) {
                                unpaired.push(begin_marker);
                                unpaired.push(marker);
                                continue;
                            }
                            let nanoseconds = capture
                                .query_result_at(frame.frame, annotation.pool, annotation.query)
                                .filter(|result| result.contains(annotation.query))
                                .and_then(|result| {
                                    let ticks = result.ticks(annotation.query)?;
                                    let period = f64::from(result.period);
                                    (period.is_finite() && period > 0.0)
                                        .then_some(ticks as f64 * period)
                                });
                            let Some(nanoseconds) = nanoseconds else {
                                unavailable.push(begin_marker);
                                unavailable.push(marker);
                                continue;
                            };
                            elapsed.push(Elapsed {
                                event: begin_marker.event,
                                end_event: marker.event,
                                label: begin_marker.label.clone(),
                                pool: annotation.pool,
                                query: annotation.query,
                                depth: frame.events[begin_index].depth,
                                nanoseconds,
                            });
                        }
                        QueryPhase::Point => unpaired.push(marker),
                    }
                }
                QueryKind::Occlusion
                | QueryKind::PipelineStatistics
                | QueryKind::TransformFeedback
                | QueryKind::Performance
                | QueryKind::VideoEncodeFeedback
                | QueryKind::AccelerationStructureProperties
                | QueryKind::Other => {
                    if annotation.phase != QueryPhase::End {
                        continue;
                    }
                    let values = capture
                        .query_result_at(frame.frame, annotation.pool, annotation.query)
                        .and_then(|result| statistics(capture, result, annotation.query));
                    match values {
                        Some(statistics) => counters.push(Counter {
                            event: index as u32,
                            label: annotation.label(),
                            pool: annotation.pool,
                            query: annotation.query,
                            depth: event.depth,
                            statistics,
                        }),
                        None => unavailable.push(Marker {
                            event: index as u32,
                            label: annotation.label(),
                            pool: annotation.pool,
                            query: annotation.query,
                        }),
                    }
                }
            }
        }
        for (_, (_, marker)) in pending_elapsed {
            unpaired.push(marker);
        }
        pairs_of(&mut spans, &points, capture, frame, &resets, &mut unpaired);
        unpaired.sort_by_key(|marker| marker.event);
        elapsed.sort_by_key(|entry| entry.event);
        points.sort_by_key(|point| point.event);
        if spans.is_empty()
            && elapsed.is_empty()
            && points.is_empty()
            && counters.is_empty()
            && unpaired.is_empty()
            && unavailable.is_empty()
        {
            return None;
        }
        Some(Self {
            device,
            period,
            valid_bits,
            wall_clock_offset_nanoseconds: clock.and_then(|clock| {
                <godray_model::vulkan::QueryClock>::wall_clock_offset_nanoseconds(clock)
            }),
            max_deviation: clock.map(|clock| clock.max_deviation),
            spans,
            elapsed,
            points,
            counters,
            unpaired,
            unavailable,
        })
    }
}

type QueryReset = (u64, ObjectId, u32, u32);

fn frame_resets(capture: &Capture, frame: &Frame) -> Vec<QueryReset> {
    capture
        .frame_ops_for(frame.frame)
        .filter_map(|operation| match operation {
            crate::frame::capture::FrameOp::QueryPoolReset(reset) => {
                Some((reset.sequence, reset.pool, reset.first, reset.count))
            }
            _ => None,
        })
        .collect()
}

fn reset_between(
    begin_event: usize,
    end_event: usize,
    pool: ObjectId,
    query: u32,
    frame: &Frame,
    resets: &[QueryReset],
) -> bool {
    let first = frame.events[begin_event].submission;
    let last = frame.events[end_event].submission;
    resets
        .iter()
        .any(|(sequence, reset_pool, first_query, count)| {
            *reset_pool == pool
                && *sequence > first
                && *sequence < last
                && covers(query, *first_query, *count)
        })
}

fn pairs_of(
    spans: &mut Vec<Span>,
    points: &[Point],
    capture: &Capture,
    frame: &Frame,
    resets: &[QueryReset],
    unpaired: &mut Vec<Marker>,
) {
    let mut groups: BTreeMap<(Option<usize>, ObjectId, u64), Vec<usize>> = BTreeMap::new();
    for (pointer, point) in points.iter().enumerate() {
        let event = &frame.events[point.event as usize];
        groups
            .entry((event.parent, point.pool, event.submission))
            .or_default()
            .push(pointer);
    }
    for pointers in groups.values() {
        let mut cursor = 0;
        while cursor < pointers.len() {
            let start = &points[pointers[cursor]];
            let Some(&next) = pointers.get(cursor + 1) else {
                unpaired.push(marker_at(start));
                break;
            };
            let end = &points[next];
            cursor += 2;
            if invalid_pair(start, end, frame, resets) {
                unpaired.push(marker_at(start));
                unpaired.push(marker_at(end));
                continue;
            }
            let paired = capture
                .query_result_at(frame.frame, start.pool, start.query)
                .zip(capture.query_result_at(frame.frame, end.pool, end.query))
                .is_some_and(|(first, last)| first.sequence == last.sequence);
            let nanoseconds = paired
                .then(|| capture.query_span(frame.frame, start.pool, start.query, end.query))
                .flatten();
            let Some(nanoseconds) = nanoseconds else {
                unpaired.push(marker_at(start));
                unpaired.push(marker_at(end));
                continue;
            };
            let start_nanoseconds = capture
                .query_elapsed(frame.frame, start.pool, start.query)
                .unwrap_or(0.0);
            spans.push(Span {
                event: start.event,
                label: start.label.clone(),
                pool: start.pool,
                depth: frame.events[start.event as usize].depth,
                begin: start.query,
                end: end.query,
                start_nanoseconds,
                nanoseconds,
            });
        }
    }
}

fn invalid_pair(start: &Point, end: &Point, frame: &Frame, resets: &[QueryReset]) -> bool {
    if start.pool != end.pool || start.query == end.query {
        return true;
    }
    let first = frame.events[start.event as usize].submission;
    let last = frame.events[end.event as usize].submission;
    resets.iter().any(|(sequence, pool, first_query, count)| {
        *pool == start.pool
            && *sequence > first
            && *sequence < last
            && (covers(start.query, *first_query, *count)
                || covers(end.query, *first_query, *count))
    })
}

fn covers(query: u32, first: u32, count: u32) -> bool {
    query >= first && query < first.saturating_add(count)
}

fn marker_at(point: &Point) -> Marker {
    Marker {
        event: point.event,
        label: point.label.clone(),
        pool: point.pool,
        query: point.query,
    }
}

fn statistics(capture: &Capture, result: &QueryResult, query: u32) -> Option<Vec<(String, u64)>> {
    let godray_model::vulkan::Object::QueryPool(pool) = &capture.objects.get(result.pool)?.object
    else {
        return None;
    };
    let mut values = Vec::new();
    for (counter, name) in pool.counter_names().into_iter().enumerate() {
        let raw = result.value(query, counter as u32)?;
        let value = pool
            .performance_counters
            .get(counter)
            .map_or(raw, |counter| counter.value(raw));
        values.push((name, value));
    }
    let partition_names = pool.per_partition_counter_names();
    let primary = pool.counters() as usize;
    if !partition_names.is_empty() && result.counters as usize > primary {
        let field_count = partition_names.len();
        let stored_partitions = (result.counters as usize - primary) / field_count;
        let encoded_partitions = pool
            .video_encode_per_partition_feedback
            .map_or(0, |(entries, _)| (entries as usize).min(stored_partitions));
        let partitions = match pool
            .picture_partition_count_counter()
            .and_then(|counter| result.value(query, counter))
            .and_then(|count| usize::try_from(count).ok())
        {
            Some(count) => count.min(encoded_partitions),
            None => partition_names
                .iter()
                .position(|name| *name == "status")
                .map_or(encoded_partitions, |status_field| {
                    (0..encoded_partitions)
                        .take_while(|partition| {
                            result
                                .value(
                                    query,
                                    (primary + partition * field_count + status_field) as u32,
                                )
                                .is_some_and(|status| status != 0)
                        })
                        .count()
                }),
        };
        for partition in 0..partitions {
            for (field, name) in partition_names.iter().enumerate() {
                let counter = (primary + partition * field_count + field) as u32;
                values.push((
                    format!("partition {partition} {name}"),
                    result.value(query, counter)?,
                ));
            }
        }
    }
    (!values.is_empty()).then_some(values)
}

pub fn query_kind(capture: &Capture, pool: ObjectId) -> Option<QueryKind> {
    match &capture.objects.get(pool)?.object {
        godray_model::vulkan::Object::QueryPool(query) => Some(query.kind),
        _ => None,
    }
}

pub fn annotate(event: &Event) -> Option<&QueryAnnotation> {
    event.query.as_ref()
}

#[derive(Clone, Debug)]
pub struct QueryAnnotation {
    pub pool: ObjectId,
    pub query: u32,
    pub kind: QueryKind,
    pub phase: QueryPhase,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueryPhase {
    Point,
    Begin,
    End,
}

impl QueryAnnotation {
    pub fn label(&self) -> String {
        format!("#{} query {}", self.pool.raw(), self.query)
    }
}
