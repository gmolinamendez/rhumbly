<?php

use DateTimeImmutable as Unused;

interface Worker
{
    public function run(): int;
}

final class LocalWorker implements Worker
{
    public function run(): int
    {
        return 7;
    }
}

function parity_leaf(): int
{
    return 1;
}

function parity_entry(Worker $worker): int
{
    $direct = parity_leaf();
    return $direct + $worker->run();
}
