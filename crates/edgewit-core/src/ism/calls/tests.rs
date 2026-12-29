/// Policies in the tests of a type that ask no API and send no message.
macro_rules! asks_nothing {
    ($node:ty) => {
        impl $crate::ism::calls::Calls for $node {
            fn call(
                &self,
                _: Option<&Value>,
                _: &str,
                _: &str,
                _: Option<&Value>,
            ) -> Result<Value, $crate::ism::calls::Refused> {
                unreachable!("the policies make no job")
            }
        }

        impl $crate::ism::calls::Channels for $node {
            fn notify(
                &self,
                _: &$crate::ism::notification::Target,
                _: &str,
                _: &str,
            ) -> Result<(), String> {
                unreachable!("the policies send no message")
            }
        }

        impl $crate::ism::history::History for $node {
            fn keep(&self, _: &[Value]) -> Result<(), String> {
                Ok(())
            }
        }
    };
}

pub(in crate::ism) use asks_nothing;
