<?php
function slow() { usleep(30000); }
function alloc() { $a = range(1, 200000); return count($a); }
slow();
echo alloc(), "\n";
