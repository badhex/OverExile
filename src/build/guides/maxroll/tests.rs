use super::*;
use serde_json::json;

#[test]
fn article_reads_published_embeds_and_keeps_prose_links() {
    let html = r#"<h1>First steps</h1><nav><a href='/poe2/planner/nope'>Other</a></nav><article>
        <h2>Skills</h2><p>Study <a href='/poe2/resources/gems'>the gems</a>.</p>
        <a href='/poe2/planner/abcd1234'>Planner</a><div data-poe2-profile='abcd1234' data-poe2-id='planner' data-poe2-variant='B'></div>
        <a href='https://example.org/poe2/planner/nope'>Another publisher</a></article>"#;
    let a = article(
        html,
        &Url::parse("https://maxroll.gg/poe2/build-guides/first-steps").unwrap(),
    )
    .unwrap();
    assert_eq!(a.planners, [("abcd1234".into(), Some("B".into()))]);
    assert!(a.notes.contains("https://maxroll.gg/poe2/resources/gems"));
    assert!(a.notes.contains("Study"));
}

#[test]
fn matching_author_steps_preserve_swaps_links_removals_and_notes() {
    let catalogue=Catalogue::new(&json!({
        "characters":{"IntFour":{"name":"Witch","ascendancies":{"Witch2":{"name":"Blood Mage"}}}},
        "items":{"bow":{"name":"Warden Bow"},"gem":{"name":"Lightning Arrow"},"support":{"name":"Rapid Attacks I"}},
        "translations":[{"name":"global","data":[{"ids":["life"],"English":[{"string":"{0} to maximum Life","format":["+#"]}]}]}]
    }).to_string()).unwrap();
    let data = json!({"activeProfile":0,"items":{"0":{"base":"bow","rarity":"rare","name":"Test Bow","stats":{"explicit":{"life":9}}}},
        "profiles":[{"id":"A","name":"Campaign","class":"IntFour","ascendancy":"Witch2","level":16,
            "equipment":{"active":0,"variants":[{"name":"Start","items":{}},{"name":"Act 2","items":{"Weapon2":0}}]},
            "skills":{"step":0,"steps":[{"name":"Start","skills":[]},{"name":"Act 2","skills":[{"gems":[{"id":"gem","level":4},{"id":"support","quality":5},{"id":"Metadata/Items/Gems/SupportGemBlindTwo"}]}]}]},
            "passives":{"active":0,"variants":[{"name":"Start","history":[2]},{"name":"Act 2","history":[2,3,{"remove":[3]},{"add":[{"id":5,"set":2},7]}],"attributes":{"2":1,"3":0}}]},
            "widgetNotes":{"skills":{"root":{"children":[{"type":"paragraph","children":[{"type":"text","text":"Aim at the ground."}]}]}}}}]});
    let p = Planner {
        name: "Bow stages".into(),
        data: data.to_string(),
    };
    let result = profile::stages(&p, &catalogue, None, None).unwrap();
    assert_eq!(result.stages.len(), 2);
    let second = &result.stages[1];
    assert!(second.name.contains("Act 2"));
    assert!(second.spec.contains("nodes=\"2,5,7\""));
    assert!(second.spec.contains("<WeaponSet2 nodes=\"5\""));
    assert!(second
        .spec
        .contains(r#"<AttributeOverride strNodes="" dexNodes="2" intNodes=""/>"#));
    assert_eq!(second.items[0].0, "Weapon 1 Swap");
    assert!(second.items[0].1.contains("+9 to maximum Life"));
    assert!(second.skill_groups.contains("Rapid Attacks I"));
    assert!(second.skill_groups.contains("Blinding Potency"));
    assert!(second.skill_groups.contains("quality=\"5\""));
    assert!(second.notes.contains("Aim at the ground."));
}

#[test]
fn maxroll_hydration_uses_the_planner_document_without_executing_script() {
    let data = json!({"state":{"loaderData":{"poe2-planner-by-id":{"profile":{"name":"Example","data":"{}"}}}}});
    let html = format!("<script>window.__remixContext = {data};void 0;</script>");
    assert_eq!(read_planner(&html).unwrap().name, "Example");
}

#[test]
fn article_only_imports_the_published_profile_and_keeps_item_mentions_as_citations() {
    let state = json!({"state":{"loaderData":{"branch-posts":{"post":{"gutenbergBlock":[{
        "blockName":"maxroll/planner-page","attributes":{"link":"https://maxroll.gg/poe2/planner/native01"},
        "plannerProfile":{"id":"native01","name":"Published build","data":{"profiles":[{"id":"A"}]}}
    }]}}}}});
    let html=format!("<h1>Example</h1><article><p>Wear <span data-poe2-profile='other002' data-poe2-id='7'>Boots</span>.</p><div data-poe2-profile='native01' data-poe2-id='planner' data-poe2-variant='A'></div></article><script>window.__remixContext = {state};</script>");
    let page = article(
        &html,
        &Url::parse("https://maxroll.gg/poe2/build-guides/example").unwrap(),
    )
    .unwrap();
    assert_eq!(page.snapshots["native01"].name, "Published build");
    assert!(page
        .notes
        .contains("https://maxroll.gg/poe2/planner/other002"));
    assert_eq!(page.planners, [("native01".into(), Some("A".into()))]);
}

#[test]
fn visible_profiles_follow_the_author_selection_and_preserve_the_unequipped_stash() {
    let game=Catalogue::new(&json!({
        "characters":{"IntFour":{"name":"Witch"}},
        "items":{"wand":{"name":"Attuned Wand"}},
        "translations":[{"name":"global","data":[{"ids":["mana"],"English":[{"string":"{0} to maximum Mana","format":["+#"]}]}]}]
    }).to_string()).unwrap();
    let profile = |id: &str, hidden: bool| {
        json!({"id":id,"name":id,"class":"IntFour","hidden":hidden,
        "passives":{"variants":[{"history":[102]}],"active":0}})
    };
    let data = json!({"profiles":[profile("Opening",false),profile("Draft",true),profile("Mapping",false)],"activeProfile":2,
        "items":{"4":{"base":"wand","rarity":"normal","stats":{"implicit":{"mana":10}}}}});
    let p = Planner {
        name: "Guide".into(),
        data: data.to_string(),
    };
    let public = profile::stages(&p, &game, None, None).unwrap();
    assert_eq!(
        public
            .stages
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["Opening", "Mapping"]
    );
    assert_eq!(public.selected, 1);
    assert_eq!(
        public.stages[1].extra_items,
        ["Rarity: NORMAL\nAttuned Wand\nImplicits: 1\n+10 to maximum Mana"]
    );
    assert!(public.stages[0].extra_items.is_empty());
    let shared = profile::stages(&p, &game, Some("Draft"), None).unwrap();
    assert_eq!(shared.stages[shared.selected].name, "Draft");
    assert!(profile::stages(&p, &game, Some("bad-id"), None).is_err());
}

#[test]
fn master_at_arms_keeps_the_third_weapon_tree() {
    let game = Catalogue::new(&json!({
        "characters":{"Duelist":{"name":"Duelist","ascendancies":{"Duelist1":{"name":"Master at Arms"}}}},
        "items":{"bow":{"name":"Bow"},"gem":{"name":"Parry"}},
        "translations":[{"name":"global","data":[{"ids":["life"],"English":[]}]}]
    }).to_string()).unwrap();
    let planner = Planner {
        name: "Eviscerate".into(),
        data: json!({"items":{"1":{"base":"bow","rarity":"normal"}},
            "profiles":[{"name":"Sand","class":"Duelist","ascendancy":"Duelist1","version":405,
            "equipment":{"variants":[{"items":{"Weapon3":1}}]},
            "skills":{"steps":[{"skills":[{"weaponSet":3,"gems":[{"id":"gem"}]}]}]},
            "passives":{"variants":[{"history":[50042,{"id":49122,"set":3},{"id":17999,"set":3}]}]}}]}).to_string(),
    };
    let result = profile::stages(&planner, &game, None, None).unwrap();
    assert!(result.stages[0]
        .spec
        .contains(r#"<WeaponSet3 nodes="17999,49122"/>"#));
    assert!(result.stages[0]
        .skill_groups
        .contains(r#"set1="false" set2="false" set3="true""#));
    assert_eq!(result.stages[0].items[0].0, "Weapon 1 Set 3");
}

#[test]
fn later_tree_history_edits_reassign_and_remove_nodes_in_published_order() {
    let nodes =
        profile::allocation(&json!([8,{"id":8,"set":2},{"add":[{"id":4,"set":1},9],"remove":[4]}]));
    assert_eq!(nodes.into_iter().collect::<Vec<_>>(), [(8, 2), (9, 0)]);
}
