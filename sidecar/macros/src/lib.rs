extern crate proc_macro;
/// #[tauri::command] 桩：sidecar 里命令是普通函数，属性原样丢弃。
#[proc_macro_attribute]
pub fn command(_attr: proc_macro::TokenStream, item: proc_macro::TokenStream) -> proc_macro::TokenStream {
    item
}
