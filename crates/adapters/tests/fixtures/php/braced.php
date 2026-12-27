<?php
namespace Braced {
    interface Store {}
    trait Refreshable {
        function refresh() {}
    }
    enum State { case Ready; }
    class Repository {
        public $left, $right;
        const LIMIT = 1;
        function save() {}
    }
    const DEFAULT_LIMIT = 1;
    function standalone() {}
}
