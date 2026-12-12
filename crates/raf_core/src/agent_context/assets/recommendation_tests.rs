use super::*;

#[test]
fn modeling_recommendations_use_authored_dimensions_style_and_budget() {
    let assets: Vec<String> = vec!["shelf_large.glb".into(), "object.glb".into()];
    let mut metadata = BTreeMap::new();
    metadata.insert(
        assets[0].clone(),
        AssetRecommendationMetadata {
            dimensions: Some([10.0, 10.0, 10.0]),
            triangles: Some(100_000),
            ..Default::default()
        },
    );
    metadata.insert(
        assets[1].clone(),
        AssetRecommendationMetadata {
            dimensions: Some([2.0, 2.0, 0.8]),
            triangles: Some(4000),
            semantic_role: Some("retail.shelf".into()),
            style: Some("stylized".into()),
            ..Default::default()
        },
    );
    let output = assets_recommend_with_metadata(
        &SceneGraph::new(),
        &assets,
        &json!({"intent":"shelf","dimensions":[2.0,2.0,0.8],"style":"stylized","max_triangles":10000}),
        false,
        None,
        &metadata,
    );
    assert_eq!(output.data["items"][0]["path"], "object.glb");
    assert_eq!(output.data["items"][0]["metadata_available"], true);
}

#[test]
fn modeling_recommendations_do_not_invent_missing_metadata() {
    let output = assets_recommend(
        &SceneGraph::new(),
        &["shelf.glb".into()],
        &json!({"intent":"shelf"}),
        false,
        None,
    );
    assert_eq!(output.data["items"][0]["metadata_available"], false);
    assert!(output.data["items"][0]["metadata"].is_null());
}
