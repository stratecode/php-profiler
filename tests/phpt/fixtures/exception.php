<?php
function thrower() { throw new RuntimeException('boom'); }
function middle() { thrower(); }
function outer() { try { middle(); } catch (RuntimeException $e) { return 'caught'; } }
echo outer(), "\n";
