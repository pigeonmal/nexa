//! Shared, stateless ordering of host observations for Live OTA admission.
//! Store eligibility, signed migration checks, and recovery are separate.

use crate::{NexaFfiStatus, status_boundary};

/// Stable wire values shared with the existing OTA store prepare call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum LiveDeferReason {
    Safe = 0,
    UnsafeTransactionBoundary = 1,
    NonInterruptibleOperation = 2,
    IncompatibleContinuation = 3,
    IncompatibleState = 4,
    NativeTransitionInProgress = 5,
    PersistentMigrationNotRollbackSafe = 6,
}

/// Validated v1 host observations. There are no optional extension bits in
/// this version: an older core cannot treat unknown required facts as safe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LiveDeferralSignals(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UnknownLiveDeferralSignals {
    unknown_bits: u32,
}

impl LiveDeferralSignals {
    const NATIVE_TRANSITION: u32 = 1 << 0;
    /// The host reports this only while its critical-flow depth is positive.
    const CRITICAL_FLOW_ACTIVE: u32 = 1 << 1;
    const ASYNC_WORK_IN_FLIGHT: u32 = 1 << 2;
    const TEXT_INPUT_FOCUSED: u32 = 1 << 3;
    const NAVIGATION_INCOMPATIBLE: u32 = 1 << 4;
    const STATE_SCHEMA_INCOMPATIBLE: u32 = 1 << 5;
    const PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE: u32 = 1 << 6;

    const ALL: u32 = Self::NATIVE_TRANSITION
        | Self::CRITICAL_FLOW_ACTIVE
        | Self::ASYNC_WORK_IN_FLIGHT
        | Self::TEXT_INPUT_FOCUSED
        | Self::NAVIGATION_INCOMPATIBLE
        | Self::STATE_SCHEMA_INCOMPATIBLE
        | Self::PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE;

    fn from_bits(bits: u32) -> Result<Self, UnknownLiveDeferralSignals> {
        let unknown_bits = bits & !Self::ALL;
        if unknown_bits != 0 {
            return Err(UnknownLiveDeferralSignals { unknown_bits });
        }
        Ok(Self(bits))
    }

    fn any(self, mask: u32) -> bool {
        self.0 & mask != 0
    }
}

/// Mirrors the original host order. No signal means only that host
/// observations do not defer; the store must still check the candidate.
fn arbitrate_live_deferral(signals: LiveDeferralSignals) -> LiveDeferReason {
    use LiveDeferReason as Reason;
    use LiveDeferralSignals as S;

    if signals.any(S::NATIVE_TRANSITION) {
        Reason::NativeTransitionInProgress
    } else if signals.any(S::CRITICAL_FLOW_ACTIVE | S::ASYNC_WORK_IN_FLIGHT) {
        Reason::NonInterruptibleOperation
    } else if signals.any(S::TEXT_INPUT_FOCUSED) {
        Reason::UnsafeTransactionBoundary
    } else if signals.any(S::NAVIGATION_INCOMPATIBLE) {
        Reason::IncompatibleContinuation
    } else if signals.any(S::STATE_SCHEMA_INCOMPATIBLE) {
        Reason::IncompatibleState
    } else if signals.any(S::PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE) {
        Reason::PersistentMigrationNotRollbackSafe
    } else {
        Reason::Safe
    }
}

const INVALID_LIVE_DEFER_REASON: u8 = u8::MAX;

/// Evaluate observations without touching a store or granting admission.
/// Reason 0 means no observed deferral; 1–6 use prepare-live wire values.
/// Invalid observations leave the output at an invalid sentinel (255).
///
/// # Safety
/// A non-null `out_defer_reason` must point to a writable byte for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nexa_runtime_arbitrate_live_deferral_v1(
    signal_bits: u32,
    out_defer_reason: *mut u8,
) -> NexaFfiStatus {
    status_boundary(|| {
        if out_defer_reason.is_null() {
            return NexaFfiStatus::NullArgument;
        }
        // SAFETY: A non-null writable output is the caller's obligation.
        unsafe { out_defer_reason.write(INVALID_LIVE_DEFER_REASON) };
        let Ok(signals) = LiveDeferralSignals::from_bits(signal_bits) else {
            return NexaFfiStatus::InvalidValue;
        };
        let reason = arbitrate_live_deferral(signals) as u8;
        // SAFETY: Same validated output as above.
        unsafe { out_defer_reason.write(reason) };
        NexaFfiStatus::Ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use LiveDeferReason as R;

    #[test]
    fn live_deferral_ffi_preserves_wire_reasons_and_rejects_unknown_signals() {
        for (signals, expected) in [
            (0, 0),
            (1, 5),
            (2, 2),
            (4, 2),
            (8, 1),
            (16, 3),
            (32, 4),
            (64, 6),
            (0x7f, 5),
            (0x7e, 2),
            (0x78, 1),
        ] {
            let mut reason = 255;
            // SAFETY: reason is a writable local for the entire call.
            assert_eq!(
                unsafe { nexa_runtime_arbitrate_live_deferral_v1(signals, &mut reason) },
                NexaFfiStatus::Ok
            );
            assert_eq!(reason, expected);
        }
        let mut reason = 0;
        // SAFETY: Valid output, deliberately invalid signal bits.
        assert_eq!(
            unsafe { nexa_runtime_arbitrate_live_deferral_v1(0x81, &mut reason) },
            NexaFfiStatus::InvalidValue
        );
        assert_eq!(reason, 255);
        // SAFETY: Null is accepted as an error without a write.
        assert_eq!(
            unsafe { nexa_runtime_arbitrate_live_deferral_v1(0, std::ptr::null_mut()) },
            NexaFfiStatus::NullArgument
        );
    }

    #[test]
    fn all_known_signal_combinations_keep_original_precedence() {
        let reason_by_first_signal = [
            R::NativeTransitionInProgress,
            R::NonInterruptibleOperation,
            R::NonInterruptibleOperation,
            R::UnsafeTransactionBoundary,
            R::IncompatibleContinuation,
            R::IncompatibleState,
            R::PersistentMigrationNotRollbackSafe,
        ];
        for bits in 0..=0x7f_u32 {
            let expected = reason_by_first_signal
                .get(bits.trailing_zeros() as usize)
                .copied()
                .unwrap_or(R::Safe);
            let signals = LiveDeferralSignals::from_bits(bits).unwrap();
            assert_eq!(arbitrate_live_deferral(signals), expected, "bits={bits:#x}");
        }
    }

    #[test]
    fn unknown_required_signal_never_reaches_arbitration() {
        for bit in 7..32 {
            let unknown_bits = 1 << bit;
            for known_bits in [0, LiveDeferralSignals::ALL] {
                assert_eq!(
                    LiveDeferralSignals::from_bits(known_bits | unknown_bits),
                    Err(UnknownLiveDeferralSignals { unknown_bits })
                );
            }
        }
    }
}
