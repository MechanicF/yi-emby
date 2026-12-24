'use strict'
// no-undef 静态检查（0.6.22）：0.6.20 更新代码用了未定义变量
// abortSignal/checkToken/downloadToken，node --check 只查语法放行，
// 真机每次检查/安装更新必抛 ReferenceError。本脚本用现有工具链的
// @babel/parser（frontend 依赖树）做作用域分析，等价 ESLint no-undef：
// 引用了作用域链+全局白名单里都不存在的标识符即失败。pack-win.sh
// 打包前强制跑，失败即停，不许带未定义变量出包。
const fs = require('node:fs')
const path = require('node:path')

function loadParser() {
  const bases = [
    path.join(__dirname, '..', '..', 'frontend'),
    path.join(__dirname, '..'),
    process.cwd(),
  ]
  for (const base of bases) {
    try {
      return require(require.resolve('@babel/parser', { paths: [base] }))
    } catch { /* try next */ }
  }
  console.error('check-no-undef: @babel/parser not found (run frontend npm ci first)')
  process.exit(2)
}
const parser = loadParser()

// Node/Electron 主进程全局：运行时 globalThis 自有属性 + CJS 包装参数。
const BASE_GLOBALS = new Set([
  ...Object.getOwnPropertyNames(globalThis),
  'require', 'module', 'exports', '__dirname', '__filename', 'global',
  'Buffer', 'process', 'console', 'setImmediate', 'clearImmediate',
])
// preload 在渲染进程上下文运行，window/document 合法；主进程不放行。
const PRELOAD_GLOBALS = new Set(['window', 'document', 'navigator', 'location', 'localStorage'])

class Scope {
  constructor(parent, type) { this.parent = parent; this.type = type; this.vars = new Set() }
  declare(name) { this.vars.add(name) }
  has(name) {
    for (let s = this; s; s = s.parent) if (s.vars.has(name)) return true
    return false
  }
  functionScope() {
    let s = this
    while (s && s.type !== 'function' && s.type !== 'program') s = s.parent
    return s || this
  }
}

function patternNames(node, out = []) {
  if (!node) return out
  switch (node.type) {
    case 'Identifier': out.push(node.name); break
    case 'ObjectPattern':
      for (const p of node.properties) {
        if (p.type === 'RestElement') patternNames(p.argument, out)
        else patternNames(p.value, out)
      }
      break
    case 'ArrayPattern':
      for (const el of node.elements) patternNames(el, out)
      break
    case 'RestElement': patternNames(node.argument, out); break
    case 'AssignmentPattern': patternNames(node.left, out); break
    default: break
  }
  return out
}

// var 声明提升到函数作用域：递归扫语句，不跨嵌套函数/类。
function hoistVars(node, fnScope) {
  if (!node || typeof node.type !== 'string') return
  if (node.type === 'VariableDeclaration' && node.kind === 'var') {
    for (const d of node.declarations) for (const n of patternNames(d.id)) fnScope.declare(n)
  }
  if (['FunctionDeclaration', 'FunctionExpression', 'ArrowFunctionExpression',
       'ClassDeclaration', 'ClassExpression'].includes(node.type)) return
  for (const key of Object.keys(node)) {
    if (key === 'loc' || key === 'range' || key === '__clone') continue
    const v = node[key]
    if (Array.isArray(v)) {
      for (const c of v) if (c && typeof c.type === 'string') hoistVars(c, fnScope)
    } else if (v && typeof v.type === 'string') hoistVars(v, fnScope)
  }
}

// 块级预声明：let/const/class/function（函数声明在块内按块作用域近似）。
function predeclareBlock(statements, scope) {
  for (const st of statements || []) {
    if (st.type === 'VariableDeclaration' && st.kind !== 'var') {
      for (const d of st.declarations) for (const n of patternNames(d.id)) scope.declare(n)
    } else if (st.type === 'FunctionDeclaration' && st.id) scope.declare(st.id.name)
    else if (st.type === 'ClassDeclaration' && st.id) scope.declare(st.id.name)
  }
}

function checkSource(code, filename, extraGlobals) {
  const ast = parser.parse(code, {
    sourceType: 'script', allowReturnOutsideFunction: true, ranges: false,
  })
  const errors = []
  const globals = new Set([...BASE_GLOBALS, ...extraGlobals])
  const report = (node) => {
    if (!globals.has(node.name)) {
      errors.push({ file: filename, line: node.loc.start.line, col: node.loc.start.column + 1, name: node.name })
    }
  }

  // 模式中的默认值/计算键是表达式引用；绑定名本身不是。
  function visitPatternExprs(node, scope) {
    if (!node) return
    switch (node.type) {
      case 'ObjectPattern':
        for (const p of node.properties) {
          if (p.type === 'RestElement') visitPatternExprs(p.argument, scope)
          else { if (p.computed) visit(p.key, scope); visitPatternExprs(p.value, scope) }
        }
        break
      case 'ArrayPattern':
        for (const el of node.elements) visitPatternExprs(el, scope)
        break
      case 'RestElement': visitPatternExprs(node.argument, scope); break
      case 'AssignmentPattern':
        visitPatternExprs(node.left, scope); visit(node.right, scope)
        break
      default: break
    }
  }
  // 赋值左侧模式：标识符是写引用，未声明即未定义（strict 模式）。
  function visitAssignTarget(node, scope) {
    if (!node) return
    switch (node.type) {
      case 'Identifier': if (!scope.has(node.name)) report(node); break
      case 'MemberExpression':
      case 'OptionalMemberExpression':
        visit(node.object, scope)
        if (node.computed) visit(node.property, scope)
        break
      case 'ObjectPattern':
        for (const p of node.properties) {
          if (p.type === 'RestElement') visitAssignTarget(p.argument, scope)
          else { if (p.computed) visit(p.key, scope); visitAssignTarget(p.value, scope) }
        }
        break
      case 'ArrayPattern':
        for (const el of node.elements) visitAssignTarget(el, scope)
        break
      case 'RestElement': visitAssignTarget(node.argument, scope); break
      case 'AssignmentPattern':
        visitAssignTarget(node.left, scope); visit(node.right, scope)
        break
      default: visit(node, scope)
    }
  }

  function visitFunction(node, scope) {
    const fn = new Scope(scope, 'function')
    if (node.type === 'FunctionExpression' && node.id) fn.declare(node.id.name)
    for (const p of node.params) for (const n of patternNames(p)) fn.declare(n)
    for (const p of node.params) visitPatternExprs(p, fn)
    if (node.body.type === 'BlockStatement') {
      hoistVars(node.body, fn)
      predeclareBlock(node.body.body, fn)
      for (const st of node.body.body) visit(st, fn)
    } else visit(node.body, fn)
  }

  function visitClass(node, scope) {
    const cls = new Scope(scope, 'block')
    if (node.id) cls.declare(node.id.name)
    if (node.superClass) visit(node.superClass, scope)
    for (const el of node.body.body) {
      if (el.computed) visit(el.key, cls)
      if (el.type === 'StaticBlock') {
        const b = new Scope(cls, 'block')
        predeclareBlock(el.body, b)
        for (const st of el.body) visit(st, b)
      } else if (el.type === 'ClassMethod' || el.type === 'ClassPrivateMethod') {
        visitFunction(el, cls) // params/body 直接挂在方法节点上
      } else if (el.value) {
        if (['FunctionExpression', 'ArrowFunctionExpression'].includes(el.value.type)) visitFunction(el.value, cls)
        else visit(el.value, cls)
      }
    }
  }

  function visit(node, scope) {
    if (!node || typeof node.type !== 'string') return
    switch (node.type) {
      case 'Program': {
        const prog = new Scope(null, 'program')
        hoistVars(node, prog)
        predeclareBlock(node.body, prog)
        for (const st of node.body) visit(st, prog)
        break
      }
      case 'BlockStatement': {
        const b = new Scope(scope, 'block')
        predeclareBlock(node.body, b)
        for (const st of node.body) visit(st, b)
        break
      }
      case 'VariableDeclaration':
        for (const d of node.declarations) {
          visitPatternExprs(d.id, scope)
          if (d.init) visit(d.init, scope)
        }
        break
      case 'FunctionDeclaration': visitFunction(node, scope); break
      case 'FunctionExpression':
      case 'ArrowFunctionExpression': visitFunction(node, scope); break
      case 'ClassDeclaration':
      case 'ClassExpression': visitClass(node, scope); break
      case 'Identifier': if (!scope.has(node.name)) report(node); break
      case 'MemberExpression':
      case 'OptionalMemberExpression':
        visit(node.object, scope)
        if (node.computed) visit(node.property, scope)
        break
      case 'ObjectExpression':
        for (const p of node.properties) {
          if (p.type === 'SpreadElement') { visit(p.argument, scope); continue }
          if (p.computed) visit(p.key, scope)
          if (p.type === 'ObjectMethod') visitFunction(p, scope)
          else visit(p.value, scope) // shorthand 时 value 即引用
        }
        break
      case 'ObjectPattern':
      case 'ArrayPattern': visitAssignTarget(node, scope); break
      case 'AssignmentExpression':
        visitAssignTarget(node.left, scope); visit(node.right, scope); break
      case 'UpdateExpression': visitAssignTarget(node.argument, scope); break
      case 'UnaryExpression':
        // typeof 未声明变量是合法 JS（不抛错），不误报卡打包；typeof x.y 仍查 x
        if (!(node.operator === 'typeof' && node.argument.type === 'Identifier')) visit(node.argument, scope)
        break
      case 'ForStatement':
      case 'ForInStatement':
      case 'ForOfStatement': {
        const loop = new Scope(scope, 'block')
        const decl = node.init || node.left
        if (decl && decl.type === 'VariableDeclaration' && decl.kind !== 'var') {
          for (const d of decl.declarations) for (const n of patternNames(d.id)) loop.declare(n)
        }
        if (node.init) visit(node.init, loop)
        if (node.left && node.type !== 'ForStatement') {
          if (node.left.type === 'VariableDeclaration') visit(node.left, loop)
          else visitAssignTarget(node.left, loop)
        }
        if (node.test) visit(node.test, loop)
        if (node.update) visit(node.update, loop)
        if (node.right) visit(node.right, loop)
        visit(node.body, loop)
        break
      }
      case 'CatchClause': {
        const c = new Scope(scope, 'block')
        if (node.param) {
          for (const n of patternNames(node.param)) c.declare(n)
          visitPatternExprs(node.param, c)
        }
        visit(node.body, c)
        break
      }
      case 'SwitchStatement': {
        visit(node.discriminant, scope)
        const sw = new Scope(scope, 'block')
        for (const cs of node.cases) predeclareBlock(cs.consequent, sw)
        for (const cs of node.cases) {
          if (cs.test) visit(cs.test, sw)
          for (const st of cs.consequent) visit(st, sw)
        }
        break
      }
      case 'LabeledStatement': visit(node.body, scope); break
      case 'BreakStatement':
      case 'ContinueStatement': break // label 不是变量引用
      case 'PrivateName':
      case 'MetaProperty':
      case 'ThisExpression':
      case 'Super': break
      default: {
        // 通用表达式/语句：递归子节点。声明类节点已在上方处理，
        // 这里不会把绑定名误报（Identifier 子节点只出现在引用位）。
        for (const key of Object.keys(node)) {
          if (key === 'loc' || key === 'range' || key === '__clone' || key === 'label') continue
          const v = node[key]
          if (Array.isArray(v)) {
            for (const c of v) if (c && typeof c.type === 'string') visit(c, scope)
          } else if (v && typeof v.type === 'string') visit(v, scope)
        }
      }
    }
  }

  visit(ast.program, null)
  return errors
}

function collectJsFiles(target) {
  const stat = fs.statSync(target)
  if (stat.isFile()) return [target]
  const out = []
  for (const e of fs.readdirSync(target, { withFileTypes: true })) {
    const p = path.join(target, e.name)
    if (e.isDirectory()) out.push(...collectJsFiles(p))
    else if (e.name.endsWith('.js') || e.name.endsWith('.cjs')) out.push(p)
  }
  return out.sort()
}

function main() {
  const args = process.argv.slice(2)
  if (args.includes('--self-test')) {
    const bad = checkSource(
      'const updateAbort = new AbortController(); if (abortSignal.aborted) throw new Error(checkToken)',
      'self-test-bad.js', [])
    const good = checkSource(
      'const updateAbort = new AbortController(); const abortSignal = updateAbort.signal; if (abortSignal.aborted) console.log(1)',
      'self-test-good.js', [])
    const ok = bad.length === 2 && good.length === 0
    console.log(`check-no-undef self-test: bad=${bad.map((e) => e.name).join(',')} good=${good.length} ${ok ? 'PASS' : 'FAIL'}`)
    process.exit(ok ? 0 : 1)
  }
  const targets = args.length ? args : [path.join(__dirname, '..', 'src')]
  let all = []
  let files = 0
  for (const t of targets) {
    for (const f of collectJsFiles(path.resolve(t))) {
      files++
      const extra = /^preload/.test(path.basename(f)) ? PRELOAD_GLOBALS : []
      all = all.concat(checkSource(fs.readFileSync(f, 'utf8'), f, extra))
    }
  }
  for (const e of all) console.error(`${e.file}:${e.line}:${e.col}  '${e.name}' is not defined  (no-undef)`)
  if (all.length) {
    console.error(`check-no-undef: FAIL ${all.length} undefined reference(s) in ${files} file(s)`)
    process.exit(1)
  }
  console.log(`check-no-undef: PASS ${files} file(s), no undefined references`)
}

if (require.main === module) main()
module.exports = { checkSource }
