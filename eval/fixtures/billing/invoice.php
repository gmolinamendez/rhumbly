<?php
namespace Eval\Billing;

class Invoice {
    public function render(): string {
        return "invoice";
    }
}

class Receipt {
    public function render(): string {
        return "receipt";
    }
}
