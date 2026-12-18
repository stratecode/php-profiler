//! Route template detection: which framework function reveals the route that
//! handles the request, and how to turn what it holds into `/orders/{id}`.
//!
//! Only the pure part lives here; reading the PHP object is in `hooks::args`.
//! An application can always set the route itself with `php_profiler_set_route()`,
//! which wins over detection.

/// A framework function whose `$this` holds the matched route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteSource {
    /// `Illuminate\Routing\Route::run()`; the route's `uri` property is the template.
    Laravel,
}

impl RouteSource {
    /// Name of the property to read from `$this`.
    pub fn property(self) -> &'static std::ffi::CStr {
        match self {
            RouteSource::Laravel => c"uri",
        }
    }

    /// `/`-prefixed template from the raw property value.
    pub fn template(self, raw: &str) -> String {
        match self {
            RouteSource::Laravel => format!("/{}", raw.trim_start_matches('/')),
        }
    }
}

/// Classifies a function by its `Class::method` name.
pub fn classify(name: &str) -> Option<RouteSource> {
    match name {
        "Illuminate\\Routing\\Route::run" => Some(RouteSource::Laravel),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_functions_are_classified() {
        assert_eq!(
            classify("Illuminate\\Routing\\Route::run"),
            Some(RouteSource::Laravel)
        );
        assert_eq!(classify("Illuminate\\Routing\\Route::bind"), None);
        assert_eq!(classify("run"), None);
    }

    #[test]
    fn laravel_template_has_one_leading_slash() {
        let s = RouteSource::Laravel;
        assert_eq!(s.template("orders/{id}"), "/orders/{id}");
        assert_eq!(s.template("/"), "/");
        assert_eq!(
            s.template("api/v1/{user}/posts/{post?}"),
            "/api/v1/{user}/posts/{post?}"
        );
    }
}
