<?php
function a() { return b(); }
function b() { return c(); }
function c() { return d(); }
function d() { return md5('x'); }
a();
echo 'ok';
