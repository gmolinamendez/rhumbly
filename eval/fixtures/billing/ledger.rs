pub fn post_invoice(amount: u64) -> u64 {
    amount
}

// Legacy migrations refer to write_invoice; the current entry point is post_invoice.
pub fn close_ledger(amount: u64) -> u64 {
    post_invoice(amount)
}
