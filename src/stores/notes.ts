import { defineStore } from 'pinia'
import {
  createTempNote,
  deleteNote,
  deleteNotes,
  deleteTempNote,
  deleteTempNotes,
  listNotes,
  listTempNotes,
  promoteTempNotes,
  saveNote,
  setNotePinned,
  setTempNotePinned,
  setTempNoteTtl,
  undoNoteDelete,
  updateTempNote,
} from '../lib/api'
import type { Note, NoteUndoResult, TempNote } from '../lib/types'

function sortPermanent(notes: Note[]): Note[] {
  return [...notes].sort(
    (a, b) =>
      Number(b.pinned) - Number(a.pinned) ||
      b.updatedAt - a.updatedAt ||
      b.id - a.id,
  )
}

function sortTemp(notes: TempNote[]): TempNote[] {
  return [...notes].sort(
    (a, b) =>
      Number(b.pinned) - Number(a.pinned) ||
      b.updatedAt - a.updatedAt ||
      b.id - a.id,
  )
}

export const useNotesStore = defineStore('notes', {
  state: () => ({
    permanent: [] as Note[],
    temp: [] as TempNote[],
    loaded: false,
    /// 底部「升华」入口要提升的临时便签 id：勾选优先，否则当前选中的临时便签
    promotableIds: [] as number[],
    /// 底部入口请求计数；NotesView 监听后先 flush 编辑器再执行升华
    promoteRequest: 0,
  }),

  actions: {
    async loadAll() {
      const [permanent, temp] = await Promise.all([listNotes(), listTempNotes()])
      this.permanent = sortPermanent(permanent)
      this.temp = sortTemp(temp)
      this.loaded = true
    },

    async createTemp(): Promise<TempNote> {
      const note = await createTempNote()
      this.temp = sortTemp([note, ...this.temp])
      return note
    },

    async updateTemp(
      id: number,
      content: string,
      tags?: string[],
      category?: string,
      title?: string,
    ): Promise<TempNote> {
      const note = await updateTempNote(id, content, tags, category, title)
      this.temp = sortTemp(
        this.temp.map((item) => (item.id === id ? note : item)),
      )
      return note
    },

    async removeTemp(id: number) {
      await deleteTempNote(id)
      this.temp = this.temp.filter((note) => note.id !== id)
    },

    /// 设置临时便签停留时间；null 表示不限
    async setTempTtl(id: number, seconds: number | null): Promise<TempNote> {
      const note = await setTempNoteTtl(id, seconds)
      this.temp = sortTemp(
        this.temp.map((item) => (item.id === id ? note : item)),
      )
      return note
    },

    /// 切换临时便签置顶状态
    async toggleTempPin(id: number, pinned: boolean): Promise<TempNote> {
      const note = await setTempNotePinned(id, pinned)
      this.temp = sortTemp(
        this.temp.map((item) => (item.id === id ? note : item)),
      )
      return note
    },

    /// 切换永久便签置顶状态
    async togglePermanentPin(id: number, pinned: boolean): Promise<Note> {
      const note = await setNotePinned(id, pinned)
      this.permanent = sortPermanent(
        this.permanent.map((item) => (item.id === id ? note : item)),
      )
      return note
    },

    /// 批量删除临时便签：只改内存，成功后同步本地列表
    async removeTemps(ids: number[]) {
      if (ids.length === 0) {
        return
      }
      await deleteTempNotes(ids)
      const removed = new Set(ids)
      this.temp = this.temp.filter((note) => !removed.has(note.id))
    },

    /// 永久便签沿用 P0 的 500ms 防抖保存入口
    async savePermanent(
      id: number,
      content: string,
      category?: string,
      title?: string,
    ): Promise<Note> {
      const saved = await saveNote(id, content, category, title)
      this.permanent = sortPermanent(
        this.permanent.map((note) => (note.id === id ? saved : note)),
      )
      return saved
    },

    async removePermanent(id: number) {
      await deleteNote(id)
      this.permanent = this.permanent.filter((note) => note.id !== id)
    },

    /// 批量删除永久便签：后端单事务提交，成功后同步本地列表
    async removePermanents(ids: number[]) {
      if (ids.length === 0) {
        return
      }
      await deleteNotes(ids)
      const removed = new Set(ids)
      this.permanent = this.permanent.filter((note) => !removed.has(note.id))
    },

    /// 撤销最近一次便签删除并重新同步两个列表
    async undoDelete(): Promise<NoteUndoResult | null> {
      const result = await undoNoteDelete()
      if (result) {
        await this.loadAll()
      }
      return result
    },

    /// 升华后重新拉取两个列表，保证永久便签与内存临时便签一致
    async promote(ids: number[]): Promise<number[]> {
      const created = await promoteTempNotes(ids)
      await this.loadAll()
      return created
    },

    setPromotableIds(ids: number[]) {
      if (
        ids.length === this.promotableIds.length &&
        ids.every((id, index) => this.promotableIds[index] === id)
      ) {
        return
      }
      this.promotableIds = [...ids]
    },

    requestPromote() {
      this.promoteRequest += 1
    },
  },
})
