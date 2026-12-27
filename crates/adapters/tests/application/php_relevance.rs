//! PHP files that hold no supported syntax are settled without a parse (FR-05).

use rhumbly_adapters::application::{AppExtraction, AppLimits, adapters};
use std::time::Duration;

fn extract(source: &str, limits: AppLimits) -> Vec<AppExtraction> {
    adapters()
        .iter()
        .filter(|adapter| adapter.supports("app/File.php"))
        .map(|adapter| adapter.extract("app/File.php", source.as_bytes(), limits))
        .collect()
}

#[test]
fn a_file_without_framework_syntax_is_complete_even_with_no_time_to_parse() {
    let source = r"<?php
class PostController extends Controller
{
    public function actionView($id)
    {
        return $this->render('view', ['model' => $this->loadModel($id)]);
    }
}
";
    let no_time = AppLimits {
        timeout: Duration::ZERO,
        ..AppLimits::default()
    };

    for extraction in extract(source, no_time) {
        assert!(extraction.facts.is_empty());
        assert!(!extraction.truncated);
    }
}

#[test]
fn an_oversized_file_is_still_reported_as_not_read() {
    let limits = AppLimits {
        max_input_bytes: 8,
        ..AppLimits::default()
    };

    assert!(
        extract("<?php class Post {}", limits)
            .iter()
            .all(|extraction| extraction.truncated)
    );
}

#[test]
fn unusual_spellings_of_supported_syntax_are_still_read() {
    for (source, expected) in [
        ("<?php VIEW ('posts.index');", "posts.index"),
        (
            "<?php return \\view/* page */('posts.index');",
            "posts.index",
        ),
        ("<?php view # page\n('posts.index');", "posts.index"),
        (
            "<?php use ILLUMINATE\\Support\\Facades\\View; View::make('posts.index');",
            "posts.index",
        ),
        (
            "<?php namespace app\\models; class Post extends Base {}",
            "app\\models\\Post",
        ),
        (
            "<?php class Post extends Base { function tags() { return $this->hasMany(Tag::class); } }",
            "Post.tags",
        ),
        (
            "<?php $this -> app -> bind('clock', Clock::class);",
            "clock",
        ),
    ] {
        let found = extract(source, AppLimits::default());
        assert!(
            found
                .iter()
                .flat_map(|extraction| &extraction.facts)
                .any(|fact| fact.name == expected),
            "{source}"
        );
    }
}
