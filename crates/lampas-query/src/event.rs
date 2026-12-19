use crate::frame::{Access, Event, EventKind, ResourceAccess};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKindFilter {
    Group(EventKindGroup),
    Exact(EventKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKindGroup {
    Draw,
    Dispatch,
    Copy,
    Resolve,
    Clear,
    Barrier,
    Pass,
    Marker,
    Present,
    Query,
    Execute,
    Build,
    State,
    Discard,
    Action,
    Other,
}

impl EventKindGroup {
    pub const NAMES: &'static [&'static str] = &[
        "draw", "dispatch", "copy", "resolve", "clear", "barrier", "pass", "marker", "present",
        "query", "execute", "build", "state", "discard", "action", "other",
    ];

    pub fn parse(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase().replace('_', "-");
        Some(match normalized.as_str() {
            "draw" | "draws" => Self::Draw,
            "dispatch" | "dispatches" => Self::Dispatch,
            "copy" => Self::Copy,
            "resolve" => Self::Resolve,
            "clear" => Self::Clear,
            "barrier" => Self::Barrier,
            "pass" => Self::Pass,
            "marker" => Self::Marker,
            "present" => Self::Present,
            "query" => Self::Query,
            "execute" => Self::Execute,
            "build" | "acceleration" | "acceleration-structure" => Self::Build,
            "state" => Self::State,
            "discard" => Self::Discard,
            "action" => Self::Action,
            "other" | "event" => Self::Other,
            _ => return None,
        })
    }

    pub fn matches(self, kind: EventKind) -> bool {
        match self {
            Self::Draw => matches!(kind, EventKind::Draw | EventKind::ExecuteIndirect),
            Self::Dispatch => matches!(
                kind,
                EventKind::Dispatch
                    | EventKind::DispatchMesh
                    | EventKind::DispatchRays
                    | EventKind::DispatchGraph
            ),
            Self::Copy => matches!(
                kind,
                EventKind::Copy
                    | EventKind::CopyTexture
                    | EventKind::CopyTiles
                    | EventKind::AtomicCopy
                    | EventKind::WriteImmediate
                    | EventKind::Convert
                    | EventKind::CopyDescriptors
            ),
            Self::Resolve => matches!(
                kind,
                EventKind::Resolve | EventKind::ResolveRegion | EventKind::ResolveQuery
            ),
            Self::Clear => kind == EventKind::Clear,
            Self::Barrier => kind == EventKind::Barrier,
            Self::Pass => kind == EventKind::RenderPass,
            Self::Marker => kind == EventKind::Marker,
            Self::Present => kind == EventKind::Present,
            Self::Query => kind == EventKind::Query,
            Self::Execute => kind == EventKind::Execute,
            Self::Build => matches!(
                kind,
                EventKind::BuildAccelerationStructure
                    | EventKind::EmitPostbuild
                    | EventKind::CopyAccelerationStructure
                    | EventKind::AccelerationStructureOperation
            ),
            Self::State => matches!(kind, EventKind::State | EventKind::StreamOutput),
            Self::Discard => kind == EventKind::Discard,
            Self::Action => kind.is_action(),
            Self::Other => kind == EventKind::Other,
        }
    }
}

impl EventKindFilter {
    pub fn parse(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase().replace('_', "-");
        if let Some(group) = EventKindGroup::parse(&normalized) {
            return Some(Self::Group(group));
        }
        EventKind::from_name(&normalized).map(Self::Exact)
    }

    pub fn matches(self, kind: EventKind) -> bool {
        match self {
            Self::Group(group) => group.matches(kind),
            Self::Exact(expected) => kind == expected,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessFilter {
    Read,
    Write,
    State,
}

impl AccessFilter {
    pub fn parse(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase().replace('_', "-");
        Some(match normalized.as_str() {
            "read" => Self::Read,
            "write" => Self::Write,
            "state" => Self::State,
            _ => return None,
        })
    }

    pub fn matches(self, access: Access) -> bool {
        match self {
            Self::Read => matches!(access, Access::Read | Access::ReadWrite),
            Self::Write => matches!(access, Access::Write | Access::ReadWrite),
            Self::State => access == Access::State,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventFilter {
    pub kinds: Vec<EventKindFilter>,
    pub find: Option<String>,
    pub resources: Vec<u32>,
    pub pipelines: Vec<u32>,
    pub access: Option<AccessFilter>,
    pub from: Option<u32>,
    pub to: Option<u32>,
}

impl EventFilter {
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
            && self.find.is_none()
            && self.resources.is_empty()
            && self.pipelines.is_empty()
            && self.access.is_none()
            && self.from.is_none()
            && self.to.is_none()
    }

    pub fn matches(&self, event: &Event) -> bool {
        if !self.kinds.is_empty() && !self.kinds.iter().any(|filter| filter.matches(event.kind)) {
            return false;
        }
        if let Some(find) = self.find.as_deref() {
            let needle = find.to_lowercase();
            if !event.label.to_lowercase().contains(&needle) {
                return false;
            }
        }
        if !self.pipelines.is_empty()
            && !event
                .pipeline
                .is_some_and(|pipeline| self.pipelines.contains(&pipeline.raw()))
        {
            return false;
        }
        if !self.resources.is_empty() || self.access.is_some() {
            let matches_access = |access: &ResourceAccess| {
                (self.resources.is_empty() || self.resources.contains(&access.resource.raw()))
                    && self
                        .access
                        .is_none_or(|filter| filter.matches(access.access))
            };
            if !event.accesses.iter().any(matches_access) {
                return false;
            }
        }
        if self.from.is_some_and(|from| event.id < from) {
            return false;
        }
        if self.to.is_some_and(|to| event.id > to) {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Event, EventKind, ResourceAccess};
    use lampas_core::ObjectId;

    fn event(id: u32, kind: EventKind, label: &str) -> Event {
        let mut event = Event::new(id, kind, label.to_owned());
        event.accesses.push(ResourceAccess {
            resource: ObjectId::from_raw(5),
            access: Access::Write,
        });
        event.accesses.push(ResourceAccess {
            resource: ObjectId::from_raw(6),
            access: Access::Read,
        });
        event.pipeline = Some(ObjectId::from_raw(9));
        event
    }

    #[test]
    fn parses_groups_and_exact_kinds() {
        let draw = EventKindFilter::parse("draw").unwrap();
        assert!(draw.matches(EventKind::Draw));
        assert!(draw.matches(EventKind::ExecuteIndirect));
        assert!(!draw.matches(EventKind::Dispatch));
        let dispatch = EventKindFilter::parse("dispatch_mesh").unwrap();
        assert!(dispatch.matches(EventKind::DispatchMesh));
        let exact = EventKindFilter::parse("dispatch-graph").unwrap();
        assert_eq!(exact, EventKindFilter::Exact(EventKind::DispatchGraph));
        assert!(EventKindFilter::parse("missing").is_none());
        assert!(
            AccessFilter::parse("write")
                .unwrap()
                .matches(Access::ReadWrite)
        );
        assert!(!AccessFilter::parse("read").unwrap().matches(Access::Write));
    }

    #[test]
    fn filters_events_by_kind_label_resource_pipeline_access_and_range() {
        let draw = event(2, EventKind::Draw, "Main Pass draw");
        let dispatch = event(3, EventKind::Dispatch, "compute blur");
        let filter = EventFilter {
            kinds: vec![EventKindFilter::parse("draw").unwrap()],
            ..Default::default()
        };
        assert!(filter.matches(&draw));
        assert!(!filter.matches(&dispatch));
        let text = EventFilter {
            find: Some("MAIN".to_owned()),
            ..Default::default()
        };
        assert!(text.matches(&draw));
        assert!(!text.matches(&dispatch));
        let resource = EventFilter {
            resources: vec![5],
            access: Some(AccessFilter::Write),
            pipelines: vec![9],
            ..Default::default()
        };
        assert!(resource.matches(&draw));
        let read_only_resource = EventFilter {
            resources: vec![5],
            access: Some(AccessFilter::Read),
            ..Default::default()
        };
        assert!(!read_only_resource.matches(&draw));
        let range = EventFilter {
            from: Some(2),
            to: Some(2),
            ..Default::default()
        };
        assert!(range.matches(&draw));
        assert!(!range.matches(&dispatch));
        assert!(EventFilter::default().is_empty());
    }
}
