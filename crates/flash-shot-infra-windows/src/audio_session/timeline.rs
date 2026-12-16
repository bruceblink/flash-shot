//! Bounded observations of FIFO-accepted PCM packets, not an A/V clock policy.
use super::LoopbackPacketPosition;
#[cfg(any(windows, test))]
use std::io;

/// Audio-side evidence only. Device frames and QPC 100 ns values have their
/// original clock domains; neither is a video timestamp. No silence insertion,
/// resampling, clock correction, or acceptance of A/V sync is implied.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PcmTimelineEvidence {
    pub sample_rate_hz: u32,
    pub positioned_packets: u64,
    /// Includes missing, explicitly invalid and overflowing device positions.
    pub unpositioned_packets: u64,
    pub timestamp_error_packets: u64,
    pub discontinuity_packets: u64,
    pub position_overflow_packets: u64,
    pub first_position: Option<LoopbackPacketPosition>,
    pub last_position: Option<LoopbackPacketPosition>,
    /// Exclusive device-frame end of the last positioned packet.
    pub last_end_device_frame: Option<u64>,
    /// Compare only consecutive trusted packet positions. Never bridge an
    /// unpositioned packet or infer missing samples from QPC time.
    pub device_gap_frames: u64,
    pub device_overlap_frames: u64,
    pub qpc_regressions: u64,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
pub(super) struct TimelineTracker {
    evidence: PcmTimelineEvidence,
    previous: Option<(LoopbackPacketPosition, u64)>,
}

#[cfg(any(windows, test))]
fn add(value: &mut u64, delta: u64) -> io::Result<()> {
    *value = value
        .checked_add(delta)
        .ok_or_else(|| io::Error::other("PCM timeline evidence counter overflow"))?;
    Ok(())
}

#[cfg(any(windows, test))]
impl TimelineTracker {
    pub(super) fn new(sample_rate_hz: u32) -> Self {
        Self {
            evidence: PcmTimelineEvidence {
                sample_rate_hz,
                ..PcmTimelineEvidence::default()
            },
            previous: None,
        }
    }

    pub(super) fn evidence(self) -> PcmTimelineEvidence {
        self.evidence
    }

    /// Tentative next state. The FIFO producer commits it only after a send
    /// succeeds, so retries, rejected packets and cancelled transfers do not
    /// become part of a successful receipt.
    pub(super) fn with_observation(
        mut self,
        frames: u32,
        position: Option<LoopbackPacketPosition>,
        discontinuity: bool,
        timestamp_error: bool,
    ) -> io::Result<Self> {
        let evidence = &mut self.evidence;
        if discontinuity {
            add(&mut evidence.discontinuity_packets, 1)?;
        }
        if timestamp_error {
            add(&mut evidence.timestamp_error_packets, 1)?;
        }
        let trusted = if timestamp_error {
            None
        } else if let Some(position) = position {
            match position.device_frames.checked_add(u64::from(frames)) {
                Some(end) => Some((position, end)),
                None => {
                    add(&mut evidence.position_overflow_packets, 1)?;
                    None
                }
            }
        } else {
            None
        };
        let Some((position, end)) = trusted else {
            add(&mut evidence.unpositioned_packets, 1)?;
            self.previous = None;
            return Ok(self);
        };
        add(&mut evidence.positioned_packets, 1)?;
        if let Some((previous, previous_end)) = self.previous {
            add(
                &mut evidence.device_gap_frames,
                position.device_frames.saturating_sub(previous_end),
            )?;
            add(
                &mut evidence.device_overlap_frames,
                previous_end.saturating_sub(position.device_frames),
            )?;
            if position.qpc_100ns < previous.qpc_100ns {
                add(&mut evidence.qpc_regressions, 1)?;
            }
        }
        if evidence.first_position.is_none() {
            evidence.first_position = Some(position);
        }
        evidence.last_position = Some(position);
        evidence.last_end_device_frame = Some(end);
        self.previous = Some((position, end));
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(device_frames: u64, qpc_100ns: u64) -> Option<LoopbackPacketPosition> {
        Some(LoopbackPacketPosition {
            device_frames,
            qpc_100ns,
        })
    }

    #[test]
    fn s2b_pcm_timeline_preserves_original_clock_domains() {
        let t = TimelineTracker::new(48_000);
        let next = t
            .with_observation(480, pos(1000, 900_000), false, false)
            .unwrap();
        assert_eq!(t.evidence().positioned_packets, 0);
        let r = next
            .with_observation(240, pos(1480, 1_000_000), false, false)
            .unwrap()
            .evidence();
        assert_eq!(r.sample_rate_hz, 48_000);
        assert_eq!(r.positioned_packets, 2);
        assert_eq!(r.first_position, pos(1000, 900_000));
        assert_eq!(r.last_position, pos(1480, 1_000_000));
        assert_eq!(r.last_end_device_frame, Some(1720));
        assert_eq!(
            (
                r.device_gap_frames,
                r.device_overlap_frames,
                r.qpc_regressions
            ),
            (0, 0, 0)
        );
    }

    #[test]
    fn s2b_pcm_timeline_records_gaps_overlaps_and_qpc_regression() {
        let r = TimelineTracker::new(48_000)
            .with_observation(480, pos(100, 1000), false, false)
            .unwrap()
            .with_observation(240, pos(600, 1200), true, false)
            .unwrap()
            .with_observation(120, pos(820, 1100), false, false)
            .unwrap()
            .evidence();
        assert_eq!(r.device_gap_frames, 20);
        assert_eq!(r.device_overlap_frames, 20);
        assert_eq!(r.qpc_regressions, 1);
        assert_eq!(r.discontinuity_packets, 1);
    }

    #[test]
    fn s2b_pcm_timeline_does_not_bridge_untrusted_positions() {
        let r = TimelineTracker::new(44_100)
            .with_observation(10, pos(100, 1000), false, false)
            .unwrap()
            .with_observation(10, None, false, false)
            .unwrap()
            .with_observation(10, pos(500, 2000), false, false)
            .unwrap()
            .with_observation(10, pos(510, 3000), true, true)
            .unwrap()
            .with_observation(10, pos(1000, 4000), false, false)
            .unwrap()
            .with_observation(10, pos(u64::MAX - 5, 5000), false, false)
            .unwrap()
            .with_observation(10, pos(2000, 6000), false, false)
            .unwrap()
            .evidence();
        assert_eq!(r.positioned_packets, 4);
        assert_eq!(r.unpositioned_packets, 3);
        assert_eq!(r.timestamp_error_packets, 1);
        assert_eq!(r.discontinuity_packets, 1);
        assert_eq!(r.position_overflow_packets, 1);
        assert_eq!(
            (
                r.device_gap_frames,
                r.device_overlap_frames,
                r.qpc_regressions
            ),
            (0, 0, 0)
        );
        assert_eq!(r.first_position, pos(100, 1000));
        assert_eq!(r.last_end_device_frame, Some(2010));
    }

    #[test]
    fn s2b_pcm_timeline_counter_overflow_is_not_a_success() {
        let mut t = TimelineTracker::new(48_000);
        t.evidence.unpositioned_packets = u64::MAX;
        assert!(t.with_observation(1, None, false, false).is_err());
        assert_eq!(t.evidence().unpositioned_packets, u64::MAX);
    }
}
