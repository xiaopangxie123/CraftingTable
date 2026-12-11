import { ref } from 'vue'

type EditableField = HTMLInputElement | HTMLTextAreaElement

/// 视图注册的扩展右键菜单项，只对匹配的文本输入框显示
export interface ContextMenuAction {
  id: string
  label: () => string
  /// 为 true 时菜单项置灰
  disabled?: () => boolean
  match: (field: EditableField) => boolean
  run: (field: EditableField) => void | Promise<void>
}

/// 当前视图注册的扩展菜单项
export const extraContextActions = ref<ContextMenuAction[]>([])

/// 注册扩展菜单项，返回注销函数
export function registerContextActions(
  actions: ContextMenuAction[],
): () => void {
  extraContextActions.value = [...extraContextActions.value, ...actions]
  return () => {
    const ids = new Set(actions.map((action) => action.id))
    extraContextActions.value = extraContextActions.value.filter(
      (action) => !ids.has(action.id),
    )
  }
}
