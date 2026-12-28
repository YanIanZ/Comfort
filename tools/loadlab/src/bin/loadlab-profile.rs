#![forbid(unsafe_code)]
//! Offline offered-work calculator for the proposed 5K mix. No sockets or timers.

const SECONDS: usize = 300;
const TICKS: usize = SECONDS * 20;
const MOVERS: usize = 2_500;
const SOCIAL: usize = 1_000;
const TRADERS: usize = 750;
const EXPLORERS: usize = 500;
const IDLE: usize = 250;

#[derive(Default, Debug, PartialEq, Eq)]
struct Mix {
    movement: usize,
    chat: usize,
    inventory_query: usize,
    inventory_transfer: usize,
    economy: usize,
    transition: usize,
    heartbeat: usize,
}

impl Mix {
    fn daily_transfer_keys(&self) -> u64 {
        self.economy as u64 * (86_400 / SECONDS as u64)
    }

    fn total(&self) -> usize {
        self.movement
            + self.chat
            + self.inventory_query
            + self.inventory_transfer
            + self.economy
            + self.transition
            + self.heartbeat
    }
}

// Stagger the first event across one period. Use integer ticks to avoid drift.
fn schedule(ticks: &mut [u16; TICKS]) -> Mix {
    let mut totals = Mix::default();
    let mut periodic = |count: usize, period: usize, offset: usize, action: fn(&mut Mix, usize)| {
        for client in 0..count {
            let phase = (client * period / count + offset) % period;
            for (i, tick) in (phase..TICKS).step_by(period).enumerate() {
                action(&mut totals, i + client);
                ticks[tick] += 1;
            }
        }
    };
    periodic(MOVERS, 4, 0, |m, _| m.movement += 1);
    periodic(SOCIAL, 40, 0, |m, _| m.chat += 1);
    periodic(SOCIAL, 40, 20, |m, _| m.movement += 1);
    periodic(TRADERS, 100, 0, |m, i| {
        if i % 5 < 3 {
            m.inventory_query += 1
        } else {
            m.inventory_transfer += 1
        }
    });
    periodic(TRADERS, 200, 50, |m, _| m.economy += 1);
    periodic(EXPLORERS, 10, 0, |m, _| m.movement += 1);
    periodic(EXPLORERS, TICKS, 0, |m, _| m.transition += 1);
    periodic(MOVERS + SOCIAL + TRADERS + EXPLORERS, 100, 0, |m, _| {
        m.heartbeat += 1
    });
    periodic(IDLE, 600, 0, |m, _| m.heartbeat += 1);
    totals
}

fn main() {
    let mut ticks = [0u16; TICKS];
    let mix = schedule(&mut ticks);
    println!(
        "{}",
        serde_json::json!({
            "mode": "offline_schedule",
            "sessions": MOVERS + SOCIAL + TRADERS + EXPLORERS + IDLE,
            "seconds": SECONDS,
            "ticks": TICKS,
            "scheduled": mix.total(),
            "frames_per_second": mix.total() / SECONDS,
            "peak_frames_per_tick": ticks.iter().max(),
            "distinct_transfer_keys_if_all_commit_in_24h": mix.daily_transfer_keys(),
            "mix": {
                "movement": mix.movement,
                "chat": mix.chat,
                "inventory_query": mix.inventory_query,
                "inventory_transfer": mix.inventory_transfer,
                "economy": mix.economy,
                "transition": mix.transition,
                "heartbeat": mix.heartbeat,
            }
        })
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_cycle_conserves_each_operation_budget() {
        let mut ticks = [0u16; TICKS];
        let mix = schedule(&mut ticks);
        assert_eq!(
            mix,
            Mix {
                movement: 4_200_000,
                chat: 150_000,
                inventory_query: 27_000,
                inventory_transfer: 18_000,
                economy: 22_500,
                transition: 500,
                heartbeat: 287_500,
            }
        );
        assert_eq!(mix.total(), 4_705_500);
        assert_eq!(
            ticks.iter().map(|&n| usize::from(n)).sum::<usize>(),
            mix.total()
        );
        assert_eq!(ticks.iter().max(), Some(&787));
        assert_eq!(mix.daily_transfer_keys(), 6_480_000);
    }
}
