use godray_core::ObjectId;
use godray_model::vulkan::command::{put_object, tag};
use godray_model::vulkan::gpa::GpaSampleBeginInfo;

use crate::layer::emit::emit_command;
use crate::layer::state;

pub fn begin_session(entry: &state::RecordingEntry, session: ObjectId) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::BEGIN_GPA_SESSION);
        put_object(writer, session);
    });
}

pub fn end_session(entry: &state::RecordingEntry, session: ObjectId) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::END_GPA_SESSION);
        put_object(writer, session);
    });
}

pub fn begin_sample(
    entry: &state::RecordingEntry,
    session: ObjectId,
    info: &GpaSampleBeginInfo,
    sample_id: u32,
) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::BEGIN_GPA_SAMPLE);
        put_object(writer, session);
        info.encode(writer)
            .expect("godray GPA sample begin info fits the capture format");
        writer.u32(sample_id);
    });
}

pub fn end_sample(entry: &state::RecordingEntry, session: ObjectId, sample_id: u32) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::END_GPA_SAMPLE);
        put_object(writer, session);
        writer.u32(sample_id);
    });
}

pub fn copy_session_results(entry: &state::RecordingEntry, session: ObjectId) {
    if !state::tables().capturing() {
        return;
    }
    emit_command(entry, |_, writer| {
        writer.u8(tag::COPY_GPA_SESSION_RESULTS);
        put_object(writer, session);
    });
}
