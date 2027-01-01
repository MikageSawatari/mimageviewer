use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{format_ident, quote};
use std::collections::HashMap;
use syn::ext::IdentExt as _;
use syn::parse::{Parse, ParseStream, Parser as _};
use syn::{Expr, Ident, LitStr, Pat, Result, Token, Type, braced, parse_macro_input};

struct FormatInput {
    literal: LitStr,
    args: Vec<Expr>,
    named: HashMap<String, usize>,
}

impl Parse for FormatInput {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let literal = input.parse()?;
        let mut args = Vec::new();
        let mut named = HashMap::new();
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let fork = input.fork();
            let is_named = fork.parse::<Ident>().is_ok()
                && fork.peek(Token![=])
                && !fork.peek(Token![==])
                && !fork.peek(Token![=>]);
            if is_named {
                let name: Ident = input.parse()?;
                input.parse::<Token![=]>()?;
                if named.insert(name.to_string(), args.len()).is_some() {
                    return Err(syn::Error::new(name.span(), "duplicate named argument"));
                }
            } else if !named.is_empty() {
                return Err(input.error("positional argument follows named argument"));
            }
            args.push(input.parse()?);
        }
        Ok(Self {
            literal,
            args,
            named,
        })
    }
}

struct Expansion {
    span: Span,
    args: Vec<Expr>,
    named: HashMap<String, usize>,
    used: Vec<bool>,
    explicit_count: usize,
    next: usize,
    parts: Vec<LitStr>,
}

impl Expansion {
    fn new(input: FormatInput) -> Self {
        let explicit_count = input.args.len();
        Self {
            span: input.literal.span(),
            args: input.args,
            named: input.named,
            used: vec![false; explicit_count],
            explicit_count,
            next: 0,
            parts: Vec::new(),
        }
    }

    fn error(&self, message: impl std::fmt::Display) -> syn::Error {
        syn::Error::new(self.span, message)
    }

    fn argument(&mut self, name: &str) -> Result<Ident> {
        let index = if name.is_empty() {
            let index = self.next;
            self.next += 1;
            index
        } else if name.bytes().all(|c| c.is_ascii_digit()) {
            name.parse::<usize>()
                .map_err(|_| self.error("invalid positional index"))?
        } else if let Some(&index) = self.named.get(name) {
            self.used[index] = true;
            return Ok(binding(index));
        } else {
            let mut ident = Ident::parse_any
                .parse_str(name)
                .map_err(|_| self.error("invalid captured argument name"))?;
            ident.set_span(self.span);
            let index = self.args.len();
            self.args.push(syn::parse_quote!(#ident));
            self.named.insert(name.to_owned(), index);
            self.used.push(true);
            return Ok(binding(index));
        };
        if index >= self.explicit_count {
            return Err(self.error(format!("argument index {index} out of range")));
        }
        self.used[index] = true;
        Ok(binding(index))
    }

    fn spec(&mut self, source: &str) -> Result<(Tokens, Ident)> {
        let mut rest = source;
        let mut fill = "";
        let mut align = "Default";
        let mut chars = rest.char_indices();
        if let Some((_, first)) = chars.next() {
            if let Some((offset, second)) = chars.next() {
                if let Some(name) = alignment(second) {
                    fill = &rest[..offset];
                    align = name;
                    rest = &rest[offset + second.len_utf8()..];
                }
            }
            if align == "Default" {
                if let Some(name) = alignment(first) {
                    align = name;
                    rest = &rest[first.len_utf8()..];
                }
            }
        }
        let sign = if rest.starts_with('+') {
            "Plus"
        } else if rest.starts_with('-') {
            "Minus"
        } else {
            "Default"
        };
        if sign != "Default" {
            rest = &rest[1..];
        }
        let alternate = rest.starts_with('#');
        if alternate {
            rest = &rest[1..];
        }
        let zero = rest.starts_with('0') && !rest.starts_with("0$");
        if zero {
            rest = &rest[1..];
        }

        let (width, tail) = self.count(rest, false)?;
        rest = tail;
        let precision = if let Some(after_dot) = rest.strip_prefix('.') {
            let (precision, tail) = self.count(after_dot, true)?;
            rest = tail;
            precision
        } else {
            quote!(::core::option::Option::None)
        };

        let (mode, method) = match rest.trim_end() {
            "" => ("Display", "show_display"),
            "?" => ("Debug", "show_debug"),
            "x?" => ("DebugLowerHex", "show_debug_lower_hex"),
            "X?" => ("DebugUpperHex", "show_debug_upper_hex"),
            "x" => ("LowerHex", "show_lower_hex"),
            "X" => ("UpperHex", "show_upper_hex"),
            "o" => ("Octal", "show_octal"),
            "b" => ("Binary", "show_binary"),
            "e" => ("LowerExp", "show_lower_exp"),
            "E" => ("UpperExp", "show_upper_exp"),
            "p" => ("Pointer", "show_pointer"),
            _ => return Err(self.error("unknown format specification")),
        };
        let fill = self.part_index(fill);
        let parts_type = parts_type();
        let align = Ident::new(align, Span::mixed_site());
        let sign = Ident::new(sign, Span::mixed_site());
        let mode = Ident::new(mode, Span::mixed_site());
        let method = Ident::new(method, Span::mixed_site());
        Ok((
            quote! {
                ::mimageviewer_safe_log::__private::Spec::new::<#parts_type, #fill>(
                    ::mimageviewer_safe_log::__private::Align::#align,
                    ::mimageviewer_safe_log::__private::Sign::#sign,
                    #alternate, #zero, #width, #precision,
                    ::mimageviewer_safe_log::__private::Mode::#mode,
                )
            },
            method,
        ))
    }

    fn count<'a>(&mut self, source: &'a str, precision: bool) -> Result<(Tokens, &'a str)> {
        if precision {
            if let Some(rest) = source.strip_prefix('*') {
                let arg = self.argument("")?;
                return Ok((quote!(::core::option::Option::Some(*#arg)), rest));
            }
        }
        let digits = source.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            if let Some(rest) = source[digits..].strip_prefix('$') {
                let arg = self.argument(&source[..digits])?;
                return Ok((quote!(::core::option::Option::Some(*#arg)), rest));
            }
            let value = source[..digits]
                .parse::<usize>()
                .map_err(|_| self.error("format count too large"))?;
            return Ok((
                quote!(::core::option::Option::Some(#value)),
                &source[digits..],
            ));
        }
        if let Some((name, rest)) = source.split_once('$') {
            if syn::parse_str::<Ident>(name).is_ok() {
                let arg = self.argument(name)?;
                return Ok((quote!(::core::option::Option::Some(*#arg)), rest));
            }
        }
        if precision {
            Err(self.error("expected format precision"))
        } else {
            Ok((quote!(::core::option::Option::None), source))
        }
    }

    fn part_index(&mut self, text: &str) -> usize {
        let index = self.parts.len();
        self.parts.push(LitStr::new(text, self.span));
        index
    }

    fn literal(&mut self, text: &str) -> Tokens {
        let index = self.part_index(text);
        let parts_type = parts_type();
        quote!(::mimageviewer_safe_log::__private::literal::<#parts_type, #index>())
    }

    fn placeholder(&mut self, body: &str) -> Result<Tokens> {
        let (name, spec) = body.split_once(':').unwrap_or((body, ""));
        // A star precision consumes an implicit positional argument before the value.
        let (spec, method) = self.spec(spec)?;
        let arg = self.argument(name.trim_end())?;
        Ok(quote! {{
            #[allow(unused_imports)]
            use ::mimageviewer_safe_log::__private::{
                KnownArg as _, WordArg as _, DisplayArg as _, DebugArg as _,
                DebugLowerHexArg as _, DebugUpperHexArg as _, LowerHexArg as _,
                UpperHexArg as _, OctalArg as _, BinaryArg as _, LowerExpArg as _,
                UpperExpArg as _, PointerArg as _,
            };
            (&&&::mimageviewer_safe_log::__private::Tag(#arg)).#method(#spec)
        }})
    }

    fn expand(mut self, source: &str) -> Result<Tokens> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                    literal.push('{');
                }
                '}' if chars.peek() == Some(&'}') => {
                    chars.next();
                    literal.push('}');
                }
                '{' => {
                    if !literal.is_empty() {
                        parts.push(self.literal(&literal));
                        literal.clear();
                    }
                    let mut body = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some('{') | None => {
                                return Err(self.error("unclosed format placeholder"));
                            }
                            Some(c) => body.push(c),
                        }
                    }
                    parts.push(self.placeholder(&body)?);
                }
                '}' => return Err(self.error("unmatched closing brace")),
                c => literal.push(c),
            }
        }
        if !literal.is_empty() {
            parts.push(self.literal(&literal));
        }
        if let Some(index) = self.used.iter().position(|used| !used) {
            return Err(syn::Error::new_spanned(
                &self.args[index],
                "unused formatting argument",
            ));
        }
        let bindings = (0..self.args.len()).map(binding);
        let args = &self.args;
        // Match scrutinee borrows preserve the temporaries and evaluate arguments once, in order.
        let parts_type = parts_type();
        let literals = &self.parts;
        Ok(quote! {{
            struct #parts_type;
            impl ::mimageviewer_safe_log::__private::FormatParts for #parts_type {
                const PARTS: &'static [&'static str] = &[#(#literals),*];
            }
            match (#(&(#args),)*) {
                (#(#bindings,)*) => ::mimageviewer_safe_log::__private::finish(&[#(#parts),*])
            }
        }})
    }
}

fn alignment(c: char) -> Option<&'static str> {
    match c {
        '<' => Some("Left"),
        '>' => Some("Right"),
        '^' => Some("Center"),
        _ => None,
    }
}

fn parts_type() -> Ident {
    Ident::new("__SafeLogFormatParts", Span::mixed_site())
}

fn binding(index: usize) -> Ident {
    format_ident!("__safe_log_arg_{index}", span = Span::mixed_site())
}

#[proc_macro]
pub fn safe_format(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as FormatInput);
    let source = input.literal.value();
    Expansion::new(input)
        .expand(&source)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn value_expression(expr: &Expr) -> Tokens {
    let arg = binding(0);
    quote! {{
        #[allow(unused_imports)]
        use ::mimageviewer_safe_log::__private::{
            KnownArg as _, WordArg as _, DebugValueArg as _, DisplayValueArg as _,
        };
        match &(#expr) {
            #arg => (&&&::mimageviewer_safe_log::__private::Tag(#arg)).perf()
        }
    }}
}

#[proc_macro]
pub fn perf_value(input: TokenStream) -> TokenStream {
    let expr = parse_macro_input!(input as Expr);
    value_expression(&expr).into()
}

struct Fields(Vec<(LitStr, Field)>);

enum Field {
    Expr(Expr),
    Nested(Fields),
    Array(Vec<Field>),
}

mod kw {
    syn::custom_keyword!(array);
}

impl Parse for Field {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        if input.peek(Token![@]) {
            input.parse::<Token![@]>()?;
            input.parse::<kw::array>()?;
            let content;
            syn::bracketed!(content in input);
            let fields = content.parse_terminated(Field::parse, Token![,])?;
            return Ok(Self::Array(fields.into_iter().collect()));
        }
        if input.peek(syn::token::Brace) {
            let fork = input.fork();
            let content;
            braced!(content in fork);
            if content.is_empty() || {
                let start = content.fork();
                start.parse::<LitStr>().is_ok() && start.peek(Token![:])
            } {
                let content;
                braced!(content in input);
                return Ok(Self::Nested(content.parse()?));
            }
        }
        Ok(Self::Expr(input.parse()?))
    }
}

impl Field {
    fn expand(&self) -> Tokens {
        match self {
            Self::Expr(expr) => value_expression(expr),
            Self::Nested(fields) => {
                let nested = fields.expand();
                quote!(::mimageviewer_safe_log::__private::nested(#nested))
            }
            Self::Array(fields) => {
                let values = fields.iter().map(Self::expand);
                quote!(::mimageviewer_safe_log::SafeValue::array([#(#values),*]))
            }
        }
    }
}

impl Parse for Fields {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut fields = Vec::new();
        while !input.is_empty() {
            let name: LitStr = input.parse()?;
            input.parse::<Token![:]>()?;
            let field = input.parse()?;
            fields.push((name, field));
            if input.is_empty() {
                break;
            }
            input.parse::<Token![,]>()?;
        }
        Ok(Self(fields))
    }
}

impl Fields {
    fn expand(&self) -> Tokens {
        let fields = self.0.iter().map(|(name, field)| {
            let value = field.expand();
            quote!((#name, #value))
        });
        quote!(::mimageviewer_safe_log::__private::fields(&[#(#fields),*]))
    }
}

#[proc_macro]
pub fn perf_fields(input: TokenStream) -> TokenStream {
    parse_macro_input!(input as Fields).expand().into()
}

struct Registration {
    ty: Type,
    words: Vec<(Pat, LitStr)>,
}

impl Parse for Registration {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let ty = input.parse()?;
        let content;
        braced!(content in input);
        let mut words = Vec::new();
        while !content.is_empty() {
            let pattern = Pat::parse_single(&content)?;
            if !matches!(pattern, Pat::Path(_) | Pat::TupleStruct(_) | Pat::Struct(_)) {
                return Err(syn::Error::new_spanned(pattern, "expected an enum variant"));
            }
            content.parse::<Token![=>]>()?;
            let word: LitStr = content.parse()?;
            words.push((pattern, word));
            if content.is_empty() {
                break;
            }
            content.parse::<Token![,]>()?;
        }
        Ok(Self { ty, words })
    }
}

#[proc_macro]
pub fn register_words(input: TokenStream) -> TokenStream {
    let Registration { ty, words } = parse_macro_input!(input as Registration);
    let arms = words
        .iter()
        .map(|(pattern, word)| quote!(#pattern => #word));
    quote! {
        impl ::mimageviewer_safe_log::__private::RegisteredWord for #ty {
            fn word(&self) -> &'static str {
                match self { #(#arms,)* }
            }
        }
    }
    .into()
}
