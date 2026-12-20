<?php
// Fixture for 032-stream-timeline.phpt: calls in a known order with measurable durations.
function step_one(): void { usleep(3000); }
function step_two(): void { usleep(2000); inner(); }
function inner(): void { usleep(4000); }
function fast(): int { return 1; }
function run(): void { step_one(); fast(); step_two(); step_one(); }
run();
