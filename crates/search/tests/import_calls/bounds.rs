use crate::common::indexed;
use crate::support::{Case, Expected, check_case_in};

const OTHER_TS: (&str, &str) = ("other.ts", "export function f(): number { return 0; }\n");

#[test]
fn hop_bound_allows_8_hops_and_refuses_9_hops() {
    for (hops, expected) in [
        (
            8usize,
            Expected::Imported {
                path: "m8.ts",
                target: "f",
            },
        ),
        (
            9usize,
            Expected::Candidates(&[("m9.ts", "f"), ("other.ts", "f")]),
        ),
    ] {
        let mut owned = vec![(
            "a.ts".to_owned(),
            "import { f } from './m1';\nexport function run() { return f(); }\n".to_owned(),
        )];
        for i in 1..hops {
            owned.push((
                format!("m{i}.ts"),
                format!("export {{ f }} from './m{}';\n", i + 1),
            ));
        }
        owned.push((
            format!("m{hops}.ts"),
            "export function f(): number { return 1; }\n".to_owned(),
        ));
        owned.push(("other.ts".to_owned(), OTHER_TS.1.to_owned()));
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_bytes()))
            .collect();
        let workspace = indexed(&refs);
        let case = Case {
            label: "hop bound",
            files: &[],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected,
        };
        let result = check_case_in(workspace.path(), &case);
        assert!(result.is_ok(), "hops={hops}: {result:?}");
    }
}

#[test]
fn file_bound_allows_64_files_and_refuses_65_files() {
    // 64 total visited files (a.ts + barrel.ts + 62 leaves) links; 65 (63 leaves) does not.
    for (leaves, linked) in [(62usize, true), (63usize, false)] {
        let mut owned = vec![(
            "a.ts".to_owned(),
            "import { f } from './barrel';\nexport function run() { return f(); }\n".to_owned(),
        )];
        let mut barrel = String::new();
        for i in 1..=leaves {
            barrel.push_str(&format!("export * from './l{i}';\n"));
            let body = if i == leaves {
                "export function f(): number { return 1; }\n"
            } else {
                "export function g(): number { return 0; }\n"
            };
            owned.push((format!("l{i}.ts"), body.to_owned()));
        }
        owned.push(("barrel.ts".to_owned(), barrel));
        owned.push(("other.ts".to_owned(), OTHER_TS.1.to_owned()));
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_bytes()))
            .collect();
        let workspace = indexed(&refs);
        let leaf_path = format!("l{leaves}.ts");
        let expected = if linked {
            Expected::Imported {
                path: &leaf_path,
                target: "f",
            }
        } else {
            Expected::Candidates(&[("l63.ts", "f"), ("other.ts", "f")])
        };
        let case = Case {
            label: "file bound",
            files: &[],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected,
        };
        let result = check_case_in(workspace.path(), &case);
        assert!(result.is_ok(), "leaves={leaves}: {result:?}");
    }
}

#[test]
fn tsconfig_extends_bound_allows_8_and_refuses_9() {
    for (levels, linked) in [(8usize, true), (9usize, false)] {
        let mut owned = vec![
            (
                "src/x.ts".to_owned(),
                "export function f(): number { return 1; }\n".to_owned(),
            ),
            ("other.ts".to_owned(), OTHER_TS.1.to_owned()),
            (
                "a.ts".to_owned(),
                "import { f } from '@/x';\nexport function run() { return f(); }\n".to_owned(),
            ),
            (
                "tsconfig.json".to_owned(),
                r#"{ "extends": "./c1.json" }"#.to_owned(),
            ),
        ];
        for i in 1..levels {
            owned.push((
                format!("c{i}.json"),
                format!(r#"{{ "extends": "./c{}.json" }}"#, i + 1),
            ));
        }
        owned.push((
            format!("c{levels}.json"),
            r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#.to_owned(),
        ));
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_bytes()))
            .collect();
        let workspace = indexed(&refs);
        let expected = if linked {
            Expected::Imported {
                path: "src/x.ts",
                target: "f",
            }
        } else {
            Expected::Candidates(&[("other.ts", "f"), ("src/x.ts", "f")])
        };
        let case = Case {
            label: "tsconfig extends bound",
            files: &[],
            call_file: "a.ts",
            caller: Some("run"),
            callee: "f",
            expected,
        };
        let result = check_case_in(workspace.path(), &case);
        assert!(result.is_ok(), "levels={levels}: {result:?}");
    }
}

#[test]
fn config_read_cap_stops_past_64_packages() {
    let mut owned = vec![
        ("other.ts".to_owned(), OTHER_TS.1.to_owned()),
        (
            "app/a.ts".to_owned(),
            "import { f } from '@scope/p0';\nexport function run() { return f(); }\n".to_owned(),
        ),
        (
            "packages/p0/src/index.ts".to_owned(),
            "export function f(): number { return 1; }\n".to_owned(),
        ),
    ];
    for i in 0..65 {
        owned.push((
            format!("packages/p{i}/package.json"),
            format!(r#"{{ "name": "@scope/p{i}" }}"#),
        ));
    }
    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_bytes()))
        .collect();
    let workspace = indexed(&refs);
    let case = Case {
        label: "65 package.json files hit 64 config read cap",
        files: &[],
        call_file: "app/a.ts",
        caller: Some("run"),
        callee: "f",
        expected: Expected::Candidates(&[("other.ts", "f"), ("packages/p0/src/index.ts", "f")]),
    };
    check_case_in(workspace.path(), &case).expect("cap must fall back cleanly");
}
