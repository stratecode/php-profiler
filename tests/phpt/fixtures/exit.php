<?php
function deep() { exit("bye\n"); }
function top() { deep(); }
top();
echo "not reached\n";
