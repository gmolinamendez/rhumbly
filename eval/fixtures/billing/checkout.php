<?php
namespace Eval\Billing;
use Eval\Billing\Invoice as CustomerInvoice;

function publish_invoice(CustomerInvoice $invoice): string {
    return $invoice->render();
}

function publish_receipt(Receipt $receipt): string {
    return $receipt->render();
}
