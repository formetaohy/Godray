use lampas_core::{GraphicsApi, ObjectId};
use lampas_frame::capture::FrameOp;
use lampas_frame::{Capture, Frame, QueryKind, QueryOrigin, QueryPhase, QueryResult, Timing};
use lampas_model::vulkan::{
    Command, Object, QueryPool, QueryPoolReset, QueueInfo, Recording, Submission, SubmissionKind,
};

fn id(raw: u32) -> ObjectId {
    ObjectId::from_raw(raw)
}

fn submit(capture: &mut Capture, sequence: u64, commands: Vec<Command>) {
    let recording = sequence as u32;
    capture.seed_commands(recording, id(100 + recording), commands);
    capture.frame_ops.push(FrameOp::Submit(Submission {
        sequence,
        queue: 0,
        frame_index: 1,
        descriptor_sequence: 0,
        kind: SubmissionKind::Submit,
        command_buffer_device_masks: Vec::new(),
        command_buffers: vec![Recording {
            buffer: id(100 + recording),
            recording,
        }],
        waits: Vec::new(),
        signals: Vec::new(),
        fence: ObjectId::NONE,
        counter_pass_index: None,
    }));
}

#[test]
fn time_elapsed_queries_pair_begin_end_and_convert_to_nanoseconds() {
    let mut capture = Capture::blank(GraphicsApi::Vulkan);
    capture.queues.insert(
        0,
        QueueInfo {
            id: 0,
            device: 0,
            family: 0,
            index: 0,
        },
    );
    let pool = id(10);
    capture.objects.insert(
        pool,
        Some(0),
        "elapsed".to_owned(),
        Object::QueryPool(QueryPool {
            kind: QueryKind::TimeElapsed,
            query_type: 1_000_173_000,
            count: 5,
            statistics: 0,
            flags: 0,
            video_profile: None,
            video_encode_feedback: None,
            video_encode_per_partition_feedback: None,
            performance_counters: Vec::new(),
            performance_queue_family: None,
            performance_passes: None,
        }),
    );
    capture.query_results.push(
        QueryResult::new(
            pool,
            0,
            1,
            0,
            5,
            1,
            2.0,
            64,
            QueryOrigin::FrameBoundary,
            vec![2500, 17, 0, 0, 500],
            Some(vec![true, false, true, true, true]),
            1,
        )
        .expect("elapsed query result"),
    );
    for query in 0..5 {
        capture.query_index.insert((pool, query), vec![0]);
    }
    submit(
        &mut capture,
        1,
        vec![
            Command::BeginQuery {
                pool,
                query: 0,
                flags: 0,
                index: 0,
            },
            Command::EndQuery {
                pool,
                query: 0,
                index: 0,
            },
            Command::BeginQuery {
                pool,
                query: 1,
                flags: 0,
                index: 0,
            },
            Command::EndQuery {
                pool,
                query: 1,
                index: 0,
            },
            Command::EndQuery {
                pool,
                query: 2,
                index: 0,
            },
            Command::BeginQuery {
                pool,
                query: 3,
                flags: 0,
                index: 0,
            },
            Command::BeginQuery {
                pool,
                query: 4,
                flags: 0,
                index: 0,
            },
        ],
    );
    submit(
        &mut capture,
        3,
        vec![Command::EndQuery {
            pool,
            query: 4,
            index: 0,
        }],
    );
    capture
        .frame_ops
        .push(FrameOp::QueryPoolReset(QueryPoolReset {
            sequence: 2,
            pool,
            frame_index: 1,
            first: 4,
            count: 1,
        }));
    capture.frames.push(1);
    let frame = Frame::build(&capture, 1).expect("frame builds");
    let timing = Timing::measure(&capture, &frame).expect("timing present");

    assert_eq!(timing.elapsed.len(), 1);
    let elapsed = &timing.elapsed[0];
    assert_eq!(elapsed.pool, pool);
    assert_eq!(elapsed.query, 0);
    assert_eq!(elapsed.nanoseconds, 5000.0);
    assert!(elapsed.end_event > elapsed.event);
    let begin = &frame.events[elapsed.event as usize];
    let end = &frame.events[elapsed.end_event as usize];
    assert_eq!(
        begin.query.as_ref().map(|query| query.phase),
        Some(QueryPhase::Begin)
    );
    assert_eq!(
        end.query.as_ref().map(|query| query.phase),
        Some(QueryPhase::End)
    );

    assert_eq!(
        timing
            .unavailable
            .iter()
            .filter(|marker| marker.query == 1)
            .count(),
        2
    );
    assert_eq!(
        timing
            .unpaired
            .iter()
            .filter(|marker| marker.query == 2)
            .count(),
        1
    );
    assert_eq!(
        timing
            .unpaired
            .iter()
            .filter(|marker| marker.query == 3)
            .count(),
        1
    );
    assert_eq!(
        timing
            .unpaired
            .iter()
            .filter(|marker| marker.query == 4)
            .count(),
        2
    );
    assert!(timing.counters.is_empty());
    assert_eq!(capture.query_duration(1, pool, 0), Some(5000.0));
    assert_eq!(capture.query_elapsed(1, pool, 0), Some(5000.0));
}
