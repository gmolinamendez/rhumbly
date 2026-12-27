use rhumbly_adapters::application::{AppExtraction, AppLimits, adapters};
mod blade;

const ADAPTER: &str = "rhumbly.framework.laravel/1";

fn extract(path: &str, source: &[u8], limits: AppLimits) -> AppExtraction {
    let adapter = adapters()
        .iter()
        .find(|adapter| adapter.descriptor().id == ADAPTER)
        .expect("Laravel adapter registered");
    assert!(adapter.supports(path));
    adapter.extract(path, source, limits)
}

fn check(path: &str, source: &str, expected: &[(&str, &str, Option<&str>, &str)]) {
    let output = extract(path, source.as_bytes(), AppLimits::default());
    assert!(!output.truncated, "{output:?}");
    let mut facts: Vec<_> = output
        .facts
        .iter()
        .map(|fact| {
            assert_eq!(fact.adapter_id, ADAPTER);
            let range = fact.byte_range;
            assert!(!source[range.start() as usize..range.end() as usize].is_empty());
            (
                fact.category.as_str(),
                fact.name.as_str(),
                fact.target.as_deref(),
                fact.certainty.as_str(),
            )
        })
        .collect();
    facts.sort_unstable();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(facts, expected);
}

#[test]
fn extracts_literal_model_declarations_with_grouped_aliases() {
    check(
        "Account.php",
        r#"<?php
namespace Domain;
use Illuminate\Database\Eloquent\{Model as Base, Attributes\Scope as QueryScope};
use Entities\Post as Entry;

class Account extends Base {
    protected $table = 'accounts';
    protected $fillable = ['email', ...EXTRA, $dynamic];
    protected $casts = ['flag' => 'boolean'];
    protected function casts(): array {
        return ['post' => Entry::class, 'ignored' => $dynamic];
    }
    public function posts() { return $this->hasMany(Entry::class); }
    public function owner() { return $this->morphTo(); }
    public function ignored() { return $this->belongsTo($dynamic); }
    public function editor() { return $this->belongsTo('Entities\Editor'); }
    public function note() { return $this->hasOne('plain text'); }
    public function scopes() {}
    public function scoped($value) {}
    public function scopeActive($query) {}
    #[QueryScope]
    protected function paid($query) {}
}
"#,
        &[
            (
                "eloquent_model",
                r"Domain\Account",
                Some("accounts"),
                "explicit",
            ),
            (
                "eloquent_attribute",
                r"Domain\Account.email",
                Some("fillable"),
                "explicit",
            ),
            (
                "eloquent_cast",
                r"Domain\Account.flag",
                Some("boolean"),
                "explicit",
            ),
            (
                "eloquent_cast",
                r"Domain\Account.post",
                Some(r"Entities\Post"),
                "explicit",
            ),
            (
                "eloquent_relation",
                r"Domain\Account.posts",
                Some(r"hasMany:Entities\Post"),
                "explicit",
            ),
            (
                "eloquent_relation",
                r"Domain\Account.owner",
                Some("morphTo"),
                "explicit",
            ),
            (
                "eloquent_relation",
                r"Domain\Account.editor",
                Some(r"belongsTo:Entities\Editor"),
                "explicit",
            ),
            ("eloquent_scope", r"Domain\Account.active", None, "explicit"),
            ("eloquent_scope", r"Domain\Account.paid", None, "explicit"),
        ],
    );
}

#[test]
fn scopes_imports_to_namespaces_and_applies_model_fallback_to_children() {
    check(
        "Models.php",
        r#"<?php
namespace Confirmed {
    use Illuminate\Foundation\Auth\User as LocalBase;
    class Member extends LocalBase {}
}
namespace App\Models {
    class Widget extends LocalBase {
        protected $hidden = ['secret'];
        protected $table = "widgets_$suffix";
    }
}
namespace Elsewhere {
    class Unrelated extends LocalBase {}
}
"#,
        &[
            ("eloquent_model", r"App\Models\Widget", None, "inferred"),
            ("eloquent_model", r"Confirmed\Member", None, "explicit"),
            (
                "eloquent_attribute",
                r"App\Models\Widget.secret",
                Some("hidden"),
                "inferred",
            ),
        ],
    );
}

#[test]
fn resolves_view_facades_and_reads_literal_render_data() {
    check(
        "Render.php",
        r#"<?php
namespace App\Web;
use Illuminate\Support\Facades\{Route as Router, View as Views};
use Illuminate\View\Component as Base;

Router::view('/show', 'users.show');
Views::make('users.show', compact('user', $dynamic));
view('users.show', ['title' => $title, $key => 1, ...$other]);
view($dynamic);
view("users.$dynamic");
View::make('wrong.facade');
"#,
        &[
            (
                "view_reference",
                "users.show",
                Some("route_view"),
                "explicit",
            ),
            ("view_reference", "users.show", Some("view"), "explicit"),
            ("view_reference", "users.show", Some("view"), "explicit"),
            ("view_parameter", "users.show.user", None, "explicit"),
            ("view_parameter", "users.show.title", None, "explicit"),
        ],
    );
    check(
        "Input.php",
        r#"<?php
namespace App\View\Components\Forms;
use Illuminate\View\Component as Base;
class Input extends Base {}
"#,
        &[(
            "blade_component",
            "x-forms.input",
            Some(r"App\View\Components\Forms\Input"),
            "inferred",
        )],
    );
}

#[test]
fn recognizes_each_supported_literal_relationship() {
    let relations = [
        "hasOne",
        "hasMany",
        "belongsTo",
        "belongsToMany",
        "hasOneThrough",
        "hasManyThrough",
        "morphOne",
        "morphMany",
        "morphToMany",
        "morphedByMany",
    ];
    let mut source =
        r"<?php namespace Domain; class Row extends \Illuminate\Database\Eloquent\Model {"
            .to_owned();
    for (index, relation) in relations.iter().enumerate() {
        source.push_str(&format!(
            "function link{index}() {{ return $this->{relation}(Other::class); }}"
        ));
    }
    source.push('}');
    let output = extract("Row.php", source.as_bytes(), AppLimits::default());
    let facts: Vec<_> = output
        .facts
        .iter()
        .filter(|fact| fact.category.as_str() == "eloquent_relation")
        .collect();
    assert!(!output.truncated);
    assert_eq!(facts.len(), relations.len());
    for (index, relation) in relations.iter().enumerate() {
        let name = format!(r"Domain\Row.link{index}");
        let target = format!(r"{relation}:Domain\Other");
        assert!(
            facts.iter().any(|fact| fact.name == name
                && fact.target.as_deref() == Some(target.as_str())
                && fact.certainty.as_str() == "explicit"),
            "missing {relation}: {facts:?}"
        );
    }
}

#[test]
fn relations_identify_models_behind_a_project_base_class() {
    check(
        "Page.php",
        r#"<?php
namespace Wiki;
class Page extends BaseModel {
    protected $fillable = ['title'];
    public function tags() { return $this->belongsToMany(Tag::class)->withPivot('order')->orderBy('order'); }
    public function newest() { return $this->hasMany(Edit::class)->latest()->first(); }
}
class Report extends BaseReport {
    protected $fillable = ['ignored'];
    public function owner() { return $this->morphTo(); }
    public function rows() { return $this->client->hasMany(Row::class); }
}
"#,
        &[
            ("eloquent_model", r"Wiki\Page", None, "inferred"),
            (
                "eloquent_attribute",
                r"Wiki\Page.title",
                Some("fillable"),
                "inferred",
            ),
            (
                "eloquent_relation",
                r"Wiki\Page.tags",
                Some(r"belongsToMany:Wiki\Tag"),
                "inferred",
            ),
        ],
    );
}

#[test]
fn chained_view_data_belongs_to_the_rendered_view() {
    check(
        "Show.php",
        r#"<?php
view('users.show')->with('user', $user)->with(['team' => $team, $dynamic => 1]);
redirect('users.show')->with('status', 'saved');
$factory->with('a', 1);
View::make('unresolved')->with('b', 1);
"#,
        &[
            ("view_reference", "users.show", Some("view"), "explicit"),
            ("view_parameter", "users.show.user", None, "explicit"),
            ("view_parameter", "users.show.team", None, "explicit"),
        ],
    );
    check(
        "Other.php",
        "<?php view('first')->getFactory()->make('second')->with('key', 1);",
        &[("view_reference", "first", Some("view"), "explicit")],
    );
}

#[test]
fn hostile_names_and_chains_stay_bounded() {
    let long = "a".repeat(300_000);
    let clauses = (0..20_000)
        .map(|index| format!("b{index},"))
        .collect::<String>();
    let grouped = format!("<?php use {long}\\{{Illuminate,{clauses}}}; class A extends b1 {{}}");
    let namespaced = format!(
        "<?php namespace {long}; class A extends B {{ function f() {{ {} }} }}",
        "return $this->hasMany(X::class);".repeat(2_000)
    );
    let chained = format!(
        "<?php namespace App\\Models; class A extends B {{ function f() {{ return $this->hasMany(X::class){}; }} }}",
        "->where(1)".repeat(50_000)
    );
    for source in [grouped, namespaced, chained] {
        let started = std::time::Instant::now();
        let output = extract("Hostile.php", source.as_bytes(), AppLimits::default());
        assert!(output.truncated, "{}", &source[..40]);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{}",
            &source[..40]
        );
    }
}
