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

pub const TOKEN_TEMPLATE: &str = r#"#![total]

alkane AspaneToken {
    storage {
        supply: u64 = "/supply",
    }

    const MINT_AMOUNT: u64 = 100000000000;
    const CAP_MINTS: u64 = 21000;
    const MAX_SUPPLY: u64 = 2100000000000000;

    ensures { transferred_self() == supply - old(supply) }

    fn next_supply(s: u64) -> u64
        requires { s <= MAX_SUPPLY }
        requires { s % MINT_AMOUNT == 0 }
        ensures { result <= MAX_SUPPLY }
        ensures { result >= s }
        ensures { s < MAX_SUPPLY => result == s + MINT_AMOUNT }
        ensures { s == MAX_SUPPLY => result == s }
    {
        if s + MINT_AMOUNT <= MAX_SUPPLY { s + MINT_AMOUNT } else { s }
    }

    #[opcode(0)]
    pub fn initialize()
        ensures { supply == 0 }
    {
        require!(storage::is_empty(supply), "already initialized");
        storage::set(supply, 0);
    }

    #[opcode(77)]
    pub fn mint()
        ensures { supply <= MAX_SUPPLY }
    {
        require!(!storage::is_empty(supply), "not initialized");
        let s = storage::get(supply);
        require!(s <= MAX_SUPPLY && s % MINT_AMOUNT == 0, "invalid supply");
        let next = next_supply(s);
        require!(next > s, "supply cap reached");
        prove! { next <= MAX_SUPPLY };
        storage::set(supply, next);
        transfer_self(MINT_AMOUNT);
    }

    #[opcode(101)]
    pub fn total_supply() -> u64 {
        require!(!storage::is_empty(supply), "not initialized");
        storage::get(supply)
    }

    #[opcode(102)]
    pub fn cap() -> u64 {
        CAP_MINTS
    }

    #[opcode(103)]
    pub fn minted() -> u64 {
        require!(!storage::is_empty(supply), "not initialized");
        storage::get(supply) / MINT_AMOUNT
    }

    #[opcode(104)]
    pub fn mint_amount() -> u64 {
        MINT_AMOUNT
    }

    #[opcode(105)]
    pub fn max_supply() -> u64 {
        MAX_SUPPLY
    }
}
"#;

pub const AMM_TEMPLATE: &str = r#"#![total]

alkane ConstantProductAmm {
    storage {
        pool: pool_pair = "/pool",
    }

    const MAX_RESERVE: u64 = 100000000;
    const FEE_SCALE: u64 = 1000;
    const FEE_FACTOR: u64 = 997;

    fn quote_math(x: u64, y: u64, dx: u64) -> u64
        requires { x > 0 && y > 0 && dx > 0 }
        requires { x <= MAX_RESERVE && y <= MAX_RESERVE && x + dx <= MAX_RESERVE }
        ensures { result < y }
        ensures { (FEE_SCALE * x + FEE_FACTOR * dx) * (y - result) >= FEE_SCALE * x * y }
        ensures { (FEE_SCALE * x + FEE_FACTOR * dx) * (y - result - 1) < FEE_SCALE * x * y }
    {
        let num = FEE_FACTOR * dx * y;
        let den = FEE_SCALE * x + FEE_FACTOR * dx;
        num / den
    }

    #[opcode(0)]
    #[incoming(2)]
    pub fn seed() {
        pool::seed(pool, MAX_RESERVE);
    }

    #[opcode(1)]
    #[incoming(1)]
    pub fn swap(min_out: u64) {
        pool::swap_with(pool, min_out, MAX_RESERVE, quote_math);
    }

    #[opcode(2)]
    pub fn state() -> bytes {
        pool::read_state(pool)
    }

    #[opcode(3)]
    pub fn quote(dir: u64, amount_in: u64) -> u64 {
        pool::quote_with(pool, dir, amount_in, MAX_RESERVE, quote_math)
    }
}
"#;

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
            title: "Aspane 21M Token",
            description: "Fixed 21,000,000-cap Alkanes token (21,000 mints of 1,000) with Z3 cap proofs.",
            source: TOKEN_TEMPLATE,
        },
        Template {
            id: "amm",
            title: "Constant-Product AMM",
            description: "0.3% fee x*y=k AMM compiling directly to Alkanes WASM with Z3 invariant proofs.",
            source: AMM_TEMPLATE,
        },
    ]
}

pub fn find_template(id: &str) -> Option<Template> {
    all_templates().into_iter().find(|t| t.id == id)
}
