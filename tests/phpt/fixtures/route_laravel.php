<?php
namespace Illuminate\Routing {
    // The same shape as Laravel's route: a public $uri template and a run() method.
    class Route
    {
        public $uri;
        public function __construct(string $uri)
        {
            $this->uri = $uri;
        }
        public function run()
        {
            return 1;
        }
    }
}

namespace {
    $path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
    if ($path === '/detected') {
        (new Illuminate\Routing\Route('api/orders/{id}'))->run();
    } elseif ($path === '/manual') {
        php_profiler_set_route('/chosen/{by}/app');
        (new Illuminate\Routing\Route('api/orders/{id}'))->run();
    }
    echo 'ok';
}
