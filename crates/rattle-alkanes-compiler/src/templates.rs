//! Built-in Rattle Alkanes contract templates (`counter`, `token`, `amm`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub source: &'static str,
}

pub const COUNTER_TEMPLATE: &str = r#"#![total]

alkane VerifiedCounter {
    storage {
        count: u64 = "/count",
    }

    const MAX_COUNT: u64 = 1000000000;

    fn next_count(current: u64, delta: u64) -> u64
        requires { current <= MAX_COUNT }
        requires { delta > 0 && delta <= MAX_COUNT - current }
        ensures { result == current + delta }
        ensures { result <= MAX_COUNT }
    {
        current + delta
    }

    #[opcode(0)]
    pub fn initialize()
        ensures { count == 0 }
    {
        require!(storage::is_empty(count), "already initialized");
        storage::set(count, 0);
    }

    #[opcode(1)]
    pub fn increment(delta: u64) -> u64
        ensures { count <= MAX_COUNT }
    {
        require!(!storage::is_empty(count), "not initialized");
        let current = storage::get(count);
        require!(current <= MAX_COUNT, "invalid storage");
        require!(delta > 0 && delta <= MAX_COUNT - current, "counter cap exceeded");
        let updated = next_count(current, delta);
        prove! { updated > current && updated <= MAX_COUNT };
        storage::set(count, updated);
        updated
    }

    #[opcode(2)]
    pub fn decrement(delta: u64) -> u64
        ensures { count <= MAX_COUNT }
    {
        require!(!storage::is_empty(count), "not initialized");
        let current = storage::get(count);
        require!(current <= MAX_COUNT, "invalid storage");
        require!(delta > 0 && delta <= current, "underflow");
        let updated = current - delta;
        storage::set(count, updated);
        updated
    }

    #[opcode(101)]
    pub fn get() -> u64 {
        require!(!storage::is_empty(count), "not initialized");
        storage::get(count)
    }

    #[opcode(102)]
    pub fn max_count() -> u64 {
        MAX_COUNT
    }
}
"#;

// The CLI, playground and contract builds all consume the same sources.
pub const TOKEN_TEMPLATE: &str = include_str!("../../../contracts/token/src/main.rt");
pub const AMM_TEMPLATE: &str = include_str!("../../../contracts/amm/src/main.rt");

pub fn all_templates() -> Vec<Template> {
    vec![
        Template {
            id: "counter",
            title: "Verified Counter",
            description: "Bounded u64 counter with overflow-free Z3 postconditions.",
            source: COUNTER_TEMPLATE,
        },
        Template {
            id: "token",
            title: "Capped Token",
            description: "Mint a fixed amount per call up to a supply cap.",
            source: TOKEN_TEMPLATE,
        },
        Template {
            id: "amm",
            title: "Constant-Product AMM",
            description: "Swap two assets with a 0.3% fee, add liquidity and redeem shares.",
            source: AMM_TEMPLATE,
        },
    ]
}

pub fn find_template(id: &str) -> Option<Template> {
    all_templates().into_iter().find(|t| t.id == id)
}
