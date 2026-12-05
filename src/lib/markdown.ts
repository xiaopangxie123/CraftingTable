import DOMPurify from 'dompurify'
import { marked } from 'marked'

/// 渲染 Markdown 并清洗 HTML，供预览区 v-html 使用
export function renderMarkdown(content: string): string {
  // 同步模式（async: false）下 parse 返回 string
  const html = marked.parse(content, {
    gfm: true,
    breaks: true,
    async: false,
  })
  return DOMPurify.sanitize(String(html))
}

/// 任务行：行首缩进 + 列表符号 + 复选框，如 `- [ ] 待办`
const TASK_LINE = /^\s*[-*+]\s+\[( |x|X)\]/

/// 返回所有任务行的源代码行号（0-based），顺序与预览中的复选框一致
export function extractTaskLines(content: string): number[] {
  const lines: number[] = []
  content.split('\n').forEach((text, index) => {
    if (TASK_LINE.test(text)) {
      lines.push(index)
    }
  })
  return lines
}

/// 切换指定行任务复选框的 `[ ]` / `[x]` 状态，非任务行原样返回
export function toggleTaskAt(content: string, line: number): string {
  const lines = content.split('\n')
  const current = lines[line]
  if (current === undefined) {
    return content
  }

  const match = /^(\s*[-*+]\s+)\[([ xX])\](.*)$/.exec(current)
  if (!match) {
    return content
  }

  const prefix = match[1] ?? ''
  const state = match[2] ?? ' '
  const rest = match[3] ?? ''
  lines[line] = `${prefix}[${state === ' ' ? 'x' : ' '}]${rest}`
  return lines.join('\n')
}
