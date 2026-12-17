<?php
for ($i = 0; $i < 25000; $i++) {
    $a = new stdClass;
    $a->self = $a; // cycle: only the collector can free it
    unset($a);
}
gc_collect_cycles();
echo "done\n";
