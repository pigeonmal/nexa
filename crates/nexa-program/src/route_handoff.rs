//! Opt-in, in-memory route handoff contract. This is not an NXAH/NXVS wire
//! version, does not negotiate a runtime ABI, and does not mount a route.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use crate::{
    DeclarationId, MAX_AOT_STATE_NAVIGATION_ROUTES, MAX_PORTABLE_SNAPSHOT_SLOTS,
    PortableStateSnapshot, PortableStateValue, StateId, StateIdentity, TemplateId, TypeFingerprint,
};

/// A stack entry refers to stable screen declaration identity, not its
/// build-local template ID. Repeated visits use distinct mount IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MountedRouteV1 {
    pub screen: DeclarationId,
    pub mount: NonZeroU64,
}

/// Trusted compiler metadata describing one positional parameter. Parameters
/// are read-only by contract; mutability of screen-local state is separate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteParameterV1 {
    pub owner: DeclarationId,
    pub declaration: StateId,
    pub fingerprint: TypeFingerprint,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteScreenV1 {
    pub template: TemplateId,
    /// Ordered by source declaration, never sorted by slot ID.
    pub parameters: Vec<RouteParameterV1>,
}

/// A trusted catalog for a single verified program, supplied separately from
/// the route path and snapshot. Edges define the supported navigation slice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RouteCatalogV1 {
    pub app_identity: String,
    pub root: DeclarationId,
    pub screens: BTreeMap<DeclarationId, RouteScreenV1>,
    pub allowed_edges: BTreeSet<(DeclarationId, DeclarationId)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RouteHandoffError {
    InvalidCatalog,
    InvalidPath,
    DuplicateMount(NonZeroU64),
    UnknownScreen(DeclarationId),
    DisallowedEdge(DeclarationId, DeclarationId),
    IncompatibleParameters(DeclarationId),
    MissingParameter(NonZeroU64, StateId),
    ParameterFingerprintMismatch(NonZeroU64, StateId),
    Limit,
}

/// One verified order/identity projection. Values are borrowed from the
/// canonical portable snapshot, not serialized again on the route path.
#[derive(Debug)]
pub struct RouteParameterValueV1<'a> {
    pub identity: StateIdentity,
    pub fingerprint: TypeFingerprint,
    pub value: &'a PortableStateValue,
}

impl RouteCatalogV1 {
    /// Validate metadata shape independently of any route stack or snapshot.
    pub fn validate(&self) -> Result<(), RouteHandoffError> {
        if self.screens.len() > MAX_AOT_STATE_NAVIGATION_ROUTES
            || self.allowed_edges.len() > MAX_PORTABLE_SNAPSHOT_SLOTS
        {
            return Err(RouteHandoffError::Limit);
        }
        if self.app_identity.is_empty()
            || self.app_identity.len() > crate::state_transfer::MAX_APP_ID_BYTES
            || !self.screens.contains_key(&self.root)
            || self.allowed_edges.iter().any(|(source, target)| {
                !self.screens.contains_key(source) || !self.screens.contains_key(target)
            })
        {
            return Err(RouteHandoffError::InvalidCatalog);
        }
        let mut templates = BTreeSet::new();
        let mut declarations = BTreeSet::new();
        for screen in self.screens.values() {
            if !templates.insert(screen.template) {
                return Err(RouteHandoffError::InvalidCatalog);
            }
            for parameter in &screen.parameters {
                if declarations.len() == MAX_PORTABLE_SNAPSHOT_SLOTS {
                    return Err(RouteHandoffError::Limit);
                }
                if !declarations.insert(parameter.declaration) {
                    return Err(RouteHandoffError::InvalidCatalog);
                }
            }
        }
        Ok(())
    }
}

/// Validate the entire mounted stack against the source and next catalogs.
/// Relative order, entry identity, screen identity, route adjacency and the
/// ordered parameter contracts must survive. Build-local template IDs may
/// move. Return no projection if any instance is incompatible; parameter
/// defaults are never substituted. The VM must separately type-check each
/// selected value against the verified destination register type.
pub fn validate_route_handoff_v1<'a>(
    source: &RouteCatalogV1,
    candidate: &RouteCatalogV1,
    path: &[MountedRouteV1],
    snapshot: &'a PortableStateSnapshot,
) -> Result<Vec<RouteParameterValueV1<'a>>, RouteHandoffError> {
    source.validate()?;
    candidate.validate()?;
    if path.len() > MAX_AOT_STATE_NAVIGATION_ROUTES {
        return Err(RouteHandoffError::Limit);
    }
    if source.app_identity != candidate.app_identity
        || source.root != candidate.root
        || path.first().is_none_or(|entry| entry.screen != source.root)
    {
        return Err(RouteHandoffError::InvalidPath);
    }

    let mut previous = None;
    let mut mounts = BTreeSet::new();
    let mut values = Vec::new();
    for entry in path {
        if !mounts.insert(entry.mount) {
            return Err(RouteHandoffError::DuplicateMount(entry.mount));
        }
        let old = source
            .screens
            .get(&entry.screen)
            .ok_or(RouteHandoffError::UnknownScreen(entry.screen))?;
        let new = candidate
            .screens
            .get(&entry.screen)
            .ok_or(RouteHandoffError::UnknownScreen(entry.screen))?;
        if let Some(parent) = previous {
            let edge = (parent, entry.screen);
            if !source.allowed_edges.contains(&edge) || !candidate.allowed_edges.contains(&edge) {
                return Err(RouteHandoffError::DisallowedEdge(parent, entry.screen));
            }
        }
        previous = Some(entry.screen);
        if old.parameters != new.parameters {
            return Err(RouteHandoffError::IncompatibleParameters(entry.screen));
        }
        if values.len().saturating_add(new.parameters.len()) > MAX_PORTABLE_SNAPSHOT_SLOTS {
            return Err(RouteHandoffError::Limit);
        }
        for parameter in &new.parameters {
            let identity = StateIdentity {
                app: candidate.app_identity.clone(),
                declaration_owner: parameter.owner,
                mounted_instance: entry.mount.get(),
                collection_item_key: None,
                state_declaration: parameter.declaration,
            };
            let (fingerprint, value) =
                snapshot
                    .get(&identity)
                    .ok_or(RouteHandoffError::MissingParameter(
                        entry.mount,
                        parameter.declaration,
                    ))?;
            if *fingerprint != parameter.fingerprint {
                return Err(RouteHandoffError::ParameterFingerprintMismatch(
                    entry.mount,
                    parameter.declaration,
                ));
            }
            values.push(RouteParameterValueV1 {
                identity,
                fingerprint: *fingerprint,
                value,
            });
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StateSnapshotEntry;

    const HOME: DeclarationId = DeclarationId(1);
    const DETAIL: DeclarationId = DeclarationId(2);
    const ORDER: StateId = StateId(3);

    fn fixture() -> (RouteCatalogV1, [MountedRouteV1; 3], PortableStateSnapshot) {
        let fingerprint = TypeFingerprint::of_canonical_type(b"i32");
        let catalog = RouteCatalogV1 {
            app_identity: "Example".into(),
            root: HOME,
            screens: BTreeMap::from([
                (
                    HOME,
                    RouteScreenV1 {
                        template: TemplateId(1),
                        parameters: vec![],
                    },
                ),
                (
                    DETAIL,
                    RouteScreenV1 {
                        template: TemplateId(2),
                        parameters: vec![RouteParameterV1 {
                            owner: DETAIL,
                            declaration: ORDER,
                            fingerprint,
                        }],
                    },
                ),
            ]),
            allowed_edges: BTreeSet::from([(HOME, DETAIL), (DETAIL, DETAIL)]),
        };
        let mount = |screen, id| MountedRouteV1 {
            screen,
            mount: NonZeroU64::new(id).unwrap(),
        };
        let path = [mount(HOME, 1), mount(DETAIL, 2), mount(DETAIL, 3)];
        let snapshot = PortableStateSnapshot::new(
            [(2, 17), (3, 29)]
                .into_iter()
                .map(|(mounted_instance, order)| StateSnapshotEntry {
                    identity: StateIdentity {
                        app: catalog.app_identity.clone(),
                        declaration_owner: DETAIL,
                        mounted_instance,
                        collection_item_key: None,
                        state_declaration: ORDER,
                    },
                    type_fingerprint: fingerprint,
                    value: PortableStateValue::I32(order),
                })
                .collect(),
        )
        .unwrap();
        (catalog, path, snapshot)
    }

    #[test]
    fn repeated_screen_parameters_bind_to_the_exact_visit() {
        let (source, path, snapshot) = fixture();
        let mut candidate = source.clone();
        candidate.screens.get_mut(&DETAIL).unwrap().template = TemplateId(42);
        let checked = validate_route_handoff_v1(&source, &candidate, &path, &snapshot).unwrap();
        assert_eq!(checked.len(), 2);
        assert_eq!(checked[0].identity.mounted_instance, 2);
        assert_eq!(checked[0].value, &PortableStateValue::I32(17));
        assert_eq!(checked[1].identity.mounted_instance, 3);
        assert_eq!(checked[1].value, &PortableStateValue::I32(29));
    }

    #[test]
    fn duplicate_mount_missing_argument_and_changed_contract_fail_closed() {
        let (source, path, snapshot) = fixture();
        let mut duplicate = path;
        duplicate[2].mount = duplicate[1].mount;
        assert_eq!(
            validate_route_handoff_v1(&source, &source, &duplicate, &snapshot).unwrap_err(),
            RouteHandoffError::DuplicateMount(path[1].mount)
        );
        assert_eq!(
            validate_route_handoff_v1(&source, &source, &path, &PortableStateSnapshot::default())
                .unwrap_err(),
            RouteHandoffError::MissingParameter(path[1].mount, ORDER)
        );
        let mut candidate = source.clone();
        candidate.screens.get_mut(&DETAIL).unwrap().parameters[0].fingerprint =
            TypeFingerprint::of_canonical_type(b"string");
        assert_eq!(
            validate_route_handoff_v1(&source, &candidate, &path, &snapshot).unwrap_err(),
            RouteHandoffError::IncompatibleParameters(DETAIL)
        );
        candidate = source.clone();
        candidate.allowed_edges.remove(&(DETAIL, DETAIL));
        assert_eq!(
            validate_route_handoff_v1(&source, &candidate, &path, &snapshot).unwrap_err(),
            RouteHandoffError::DisallowedEdge(DETAIL, DETAIL)
        );
    }
}
