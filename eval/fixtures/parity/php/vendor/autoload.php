<?php
// Dependency-free fixture for scip-php, which supplies Composer's ClassLoader.
require_once __DIR__ . '/../src/parity.php';

return new \Composer\Autoload\ClassLoader();
