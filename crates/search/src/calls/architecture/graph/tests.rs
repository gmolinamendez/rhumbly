use super::cycles;

#[test]
fn cycles_groups_two_and_three_node_components_without_merging_one_way_links() {
    let outgoing = vec![
        vec![1],
        vec![0, 2],
        vec![3, 4],
        vec![4],
        vec![2, 3, 5],
        vec![5],
        vec![],
    ];
    let incoming = vec![
        vec![1],
        vec![0],
        vec![1, 4],
        vec![2, 4],
        vec![2, 3],
        vec![4, 5],
        vec![],
    ];

    assert_eq!(
        cycles(&outgoing, &incoming),
        vec![vec![0, 1], vec![2, 3, 4]]
    );
}
