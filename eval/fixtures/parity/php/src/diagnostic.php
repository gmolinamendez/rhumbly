<?php
// Deliberate type error for diagnostics parity.
function broken(): int
{
    return "wrong";
}
