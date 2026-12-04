module.exports = grammar({
  name: 'parlang',

  word: $ => $.identifier,

  extras: $ => [/\s/, $.doc_comment, $.line_comment, $.block_comment],

  externals: $ => [$.block_comment],

  rules: {
    source_file: $ => repeat($._item),

    _item: $ => choice(
      $.let_binding,
      $.fun_binding,
      $.rec_binding,
      $.data_head,
      $.type_head,
      $.field_label,
      $.projection,
      $.boolean,
      $.float,
      $.integer,
      $.char,
      $.string,
      $.qualified_name,
      $.constructor,
      $.identifier,
      $.wildcard,
      $.operator,
      $.backtick_operator,
      'in',
      'if',
      'then',
      'else',
      'match',
      'with',
      'import',
      'module',
      'qualified',
      'hiding',
      'as',
      'deriving',
      '..',
      '(',
      ')',
      '{',
      '}',
      ',',
      ';',
      '|',
      ':',
      '=',
      '->',
      '=>',
      'class',
      'instance',
      'where',
      'do',
      'infix',
      'infixl',
      'infixr',
    ),

    let_binding: $ => seq(
      'let',
      choice(
        field('name', $.identifier),
        seq('(', field('name', choice($.operator, $.backtick_operator)), ')'),
      ),
    ),

    fun_binding: $ => seq('fun', optional('('), field('parameter', $.identifier)),

    rec_binding: $ => seq('rec', field('name', $.identifier)),

    data_head: $ => seq(
      'data',
      field('name', $.constructor),
      repeat(field('parameter', $.identifier)),
      '=',
    ),

    type_head: $ => seq('type', field('name', $.constructor)),

    field_label: $ => prec(1, seq(field('name', $.identifier), ':')),

    projection: $ => seq('.', field('field', choice($.integer, $.identifier))),

    doc_comment: $ => token(prec(2, /--[ \t]*[|^].*/)),

    line_comment: $ => token(prec(1, /--.*/)),

    float: $ => /-?\d+\.\d+/,

    integer: $ => /-?\d+/,

    identifier: $ => /[a-z][a-zA-Z0-9_]*/,

    constructor: $ => /[A-Z][a-zA-Z0-9_]*/,

    qualified_name: $ => token(prec(2, /[A-Z][a-zA-Z0-9_]*\.([A-Za-z][a-zA-Z0-9_]*|[!#$%&*+\-\/<=>?@\\^|~:]+)/)),

    wildcard: $ => '_',

    boolean: $ => choice('true', 'false'),

    // Any run of operator characters. Unlike the parser this also swallows a
    // '-' before a digit or another '-' inside a run; highlighting only.
    operator: $ => /[!#$%&*+\-\/<=>?@\\^|~:]+/,

    backtick_operator: $ => seq('`', field('name', choice($.identifier, $.qualified_name)), '`'),

    escape_sequence: $ => token.immediate(/\\[ntr\\"'0]/),

    char: $ => seq(
      "'",
      choice(token.immediate(/[^'\\]/), $.escape_sequence),
      token.immediate("'"),
    ),

    string: $ => seq(
      '"',
      repeat(choice(token.immediate(prec(1, /[^"\\]+/)), $.escape_sequence)),
      token.immediate('"'),
    ),
  },
});
