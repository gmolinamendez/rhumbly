use crate::{
    DaemonError,
    wire::{DiagnosticsParams, SemanticParams, WireHierarchyDirection, WireSemanticOperation},
};
use rhumbly_adapters::lsp_live::validate_new_name;

pub(super) fn validate_semantic_params(params: &SemanticParams) -> Result<(), DaemonError> {
    validate_preview_params(params)?;
    if params.include_declaration && params.operation != WireSemanticOperation::References {
        return Err(DaemonError::InvalidRequest(
            "include_declaration applies only to references".to_owned(),
        ));
    }
    if params.query.is_some() && params.operation != WireSemanticOperation::WorkspaceSymbols {
        return Err(DaemonError::InvalidRequest(
            "query applies only to workspace_symbols".to_owned(),
        ));
    }
    if let Some(dir) = params.direction {
        match params.operation {
            WireSemanticOperation::CallHierarchy => {
                if matches!(
                    dir,
                    WireHierarchyDirection::Supertypes | WireHierarchyDirection::Subtypes
                ) {
                    return Err(DaemonError::InvalidRequest(
                        "call_hierarchy direction must be incoming, outgoing, or both".to_owned(),
                    ));
                }
            }
            WireSemanticOperation::TypeHierarchy => {
                if matches!(
                    dir,
                    WireHierarchyDirection::Incoming | WireHierarchyDirection::Outgoing
                ) {
                    return Err(DaemonError::InvalidRequest(
                        "type_hierarchy direction must be supertypes, subtypes, or both".to_owned(),
                    ));
                }
            }
            _ => {
                return Err(DaemonError::InvalidRequest(
                    "direction applies only to call_hierarchy and type_hierarchy".to_owned(),
                ));
            }
        }
    }
    let no_offset_op = matches!(
        params.operation,
        WireSemanticOperation::Symbols
            | WireSemanticOperation::WorkspaceSymbols
            | WireSemanticOperation::OrganizeImports
            | WireSemanticOperation::Format
    );
    if no_offset_op && params.byte_offset.is_some() {
        return Err(DaemonError::InvalidRequest(
            "operation does not accept byte_offset".to_owned(),
        ));
    }
    if !no_offset_op && params.byte_offset.is_none() {
        return Err(DaemonError::InvalidRequest(
            "point operation requires byte_offset".to_owned(),
        ));
    }
    Ok(())
}

fn validate_preview_params(params: &SemanticParams) -> Result<(), DaemonError> {
    if (params.operation == WireSemanticOperation::Rename) != params.new_name.is_some() {
        return Err(DaemonError::InvalidRequest(
            "new_name is required for rename and applies only to rename".into(),
        ));
    }
    if let Some(name) = &params.new_name {
        validate_new_name(name)?;
    }
    if let Some(end) = params.end_byte_offset
        && (!matches!(
            params.operation,
            WireSemanticOperation::CodeActions | WireSemanticOperation::QuickFix
        ) || params.byte_offset.is_none_or(|start| start > end))
    {
        return Err(DaemonError::InvalidRequest(
            "end_byte_offset requires code_actions or quick_fix and must follow byte_offset".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_diagnostics_params(params: &DiagnosticsParams) -> Result<(), DaemonError> {
    if !params.workspace && params.path.is_none() {
        return Err(DaemonError::InvalidRequest(
            "diagnostics requires path unless workspace is true".to_owned(),
        ));
    }
    Ok(())
}
