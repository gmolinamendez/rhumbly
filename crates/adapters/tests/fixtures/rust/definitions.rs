mod outer {
    mod inner {
        struct Repository<T>(T);

        trait Refreshable {
            fn refresh(&self);
            const COUNT: u8;
            type Output;
        }

        impl<T> Repository<T> {
            fn new(value: T) -> Self { Self(value) }
        }

        impl<T> Refreshable for Repository<T> {
            fn refresh(&self) {}
        }

        macro_rules! define { () => {} }
        const LIMIT: u32 = 10;
        static DEFAULT: u32 = LIMIT;
        type Count = u32;
        enum State { Ready }
        union Number { n: u32 }
        fn standalone() {
            fn nested() {}
            impl Repository<u8> {
                fn nested_impl() {}
            }
        }
    }
}
