//! Names of field-less public enums' values.

/// Implements `name` and `FromStr` on field-less enum `$kind` from all its `$variant`s, which the
/// exhaustive match checks; `$rest` joins the inherent impl.
macro_rules! names {
    ($kind:ident { $($variant:ident),+ $(,)? } $($rest:tt)*) => {
        impl $kind {
            /// The variant's name.
            #[must_use = "it has no effect but its result"]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }

            $($rest)*
        }

        impl core::str::FromStr for $kind {
            type Err = crate::PdfError;

            /// The value whose [`Self::name`] is `name`; [`ErrorCode::InvalidArgument`](crate::ErrorCode::InvalidArgument) for none.
            fn from_str(name: &str) -> Result<Self, Self::Err> {
                match name {
                    $(stringify!($variant) => Ok(Self::$variant),)+
                    _ => Err(crate::PdfError {
                        message: format!("unknown name '{name}'"),
                        ..crate::PdfError::new(
                            crate::ErrorCode::InvalidArgument,
                            concat!(stringify!($kind), "::from_str"),
                        )
                    }),
                }
            }
        }
    };
}

pub(crate) use names;
