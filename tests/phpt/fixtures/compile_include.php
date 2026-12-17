<?php
function loader()
{
    require __DIR__ . '/compile_included.inc';
}
loader();
require_once __DIR__ . '/compile_included.inc'; // already loaded: not compiled again
echo "done\n";
